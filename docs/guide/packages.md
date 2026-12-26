---
title: "Your own packages"
description: "Build a program the catalog doesn't have, or your own version of one it has, from a short package file, package.nami."
---

## Build a program from source

A package of your own is a package file, `package.nami`, in a folder of its own. nami builds it with nixpkgs' standard build, in a sandbox.

```nami file="packages/hello/package.nami"
package hello {
	version 2.12.1
	source {
		url "https://ftp.gnu.org/gnu/hello/hello-2.12.1.tar.gz"
		sha256 "8d99142afd92576f30b0cd7cb42a8dc6809998bc5d607d88761f512e26c7db20"
	}
}
```

```sh
nami build ./packages/hello
```

```text
built /nix/store/...-hello-2.12.1
```

hello uses `./configure && make && make install`, which the standard build already knows, so the package file needs nothing more. Building it again does nothing: the same file always gives the same result.

## Write a package file from a link

`nami package from-url` writes the package file for you, from a GitHub, GitLab or Codeberg repository (its latest release, or its newest tag), a release's page, or any tarball or zip. It works for Rust, Go, Python and Node.js projects, and for projects built with Meson, CMake, `configure` or `make`.

```sh
nami package from-url https://github.com/sharkdp/hexyl
nami build ./hexyl
```

```text
hexyl 0.17.0: https://github.com/sharkdp/hexyl/archive/refs/tags/v0.17.0.tar.gz
a Rust project, built with Cargo; its crates come as its Cargo.lock pins them
✓ Wrote hexyl/package.nami
  Check it, then build it: nami build ./hexyl
```

The libraries a project needs are looked up in the catalog and written into the package file. The download's hash goes in `nami.lock` next to it, so there's none to write by hand. For source code you already have, `nami package new <folder>` does the same, and `nami package update ./hexyl` moves a package file to the project's newest release.

## Install your package

Install it by its folder. It's built if needed, then installed.

```sh
nami install ./packages/hello
```

```nami file="~/.config/nami/user.nami" diff
  from nixpkgs import ripgrep
+ from ./packages import hello

  user ada {
  	packages {
  		ripgrep
+ 		hello
  	}
  }
```

Any nami file can list the folder the same way. The import says which one you get: `from ./packages import hello` is yours, `from nixpkgs import hello` the catalog's.

## Check a download's hash

Each download has a `sha256`. A download that doesn't match stops the build and prints the hash it got.

```sh
sha256sum hello-2.12.1.tar.gz     # or put in any 64 hex digits and copy the real one from the error
```

A `source ./src` uses a folder next to the package file instead, and needs no hash.

## Add libraries and build tools

Libraries and the tools needed for the build go in `requires`. Listing `cmake` or `meson` there makes the build use it.

```nami file="packages/zcat-lite/package.nami"
from nixpkgs import {
	cmake
	zlib
}

package zcat-lite {
	version 0.1.0
	source ./src
	requires {
		cmake
		zlib
	}
	cmake-flags [
		"-DGREETING=nami"
	]
}
```

An entry can be a catalog name, one output of a package (`libgcc.lib`; `nami info` lists them), or another package's folder. Only what the result really uses is installed with it, so CMake doesn't come along.

## Change a build step

The standard build runs unpack, patch, configure, build, check, install and fixup. You replace a step only when it doesn't fit.

```nami file="packages/greet/package.nami"
package greet {
	version 1.0
	source ./src
	patches [
		./fix-paths.patch  // applied with patch -p1
	]
	make-flags [
		"CC=cc"
	]
	install `
		install -Dm755 greet $out/bin/greet
		`
}
```

`configure-flags`, `meson-flags`, `build`, `check` and `build-environment` work the same way; [Options](https://namios.dev/docs/reference/options) has each. `build-environment` is only for the build; a program's environment when it runs goes in `environment`.

## Package a prebuilt program

Many apps come only as a finished program that looks for its libraries in `/usr/lib`. `autoPatchelfHook` points it at the libraries in `requires` instead.

```nami file="packages/bat-bin/package.nami"
from nixpkgs import {
	autoPatchelfHook
	libgcc.lib
}

package bat-bin {
	version 0.27.0
	source {
		url "https://github.com/sharkdp/bat/releases/download/v0.27.0/bat-v0.27.0-x86_64-unknown-linux-gnu.tar.gz"
		sha256 "0ac86f417ef02d5dc07ac641c84ee979d3781a6482656fa957b3803737955223"
	}
	requires {
		autoPatchelfHook
		libgcc.lib  // for libgcc_s.so.1
	}
	install `
		install -Dm755 bat $out/bin/bat
		`
}
```

If a library is missing, the build names it (`could not satisfy dependency libfoo.so.1`). Find its package with `nami search` and add it to `deps`. The [vscode example](https://namios.dev/docs/reference/examples#packages-vscode) is a full one.

A finished program is made for one kind of processor. To package it for x86_64 and ARM computers both, give a download for each under `source`. Each computer builds from its own, and one that isn't listed says so.

```nami
package bat-bin {
	version 0.27.0
	source {
		x86_64-linux {
			url "https://github.com/sharkdp/bat/releases/download/v0.27.0/bat-v0.27.0-x86_64-unknown-linux-gnu.tar.gz"
			sha256 "0ac86f417ef02d5dc07ac641c84ee979d3781a6482656fa957b3803737955223"
		}
		aarch64-linux {
			url "https://github.com/sharkdp/bat/releases/download/v0.27.0/bat-v0.27.0-aarch64-unknown-linux-gnu.tar.gz"
			sha256 "…"
		}
	}
}
```

## Follow the newest release

A program its makers publish on GitHub can follow their releases, with no version or hash to change by hand. (On Linux for now: a Mac doesn't build packages from source yet.) Write `version latest`, and in `source` the repo and which file of each release to take. `*` stands for any text, so the pattern still matches when the version in the file name changes.

```nami file="packages/bat-bin/package.nami"
from nixpkgs import {
	autoPatchelfHook
	libgcc.lib
}

package bat-bin {
	version latest
	source {
		github "sharkdp/bat"
		asset "bat-*-x86_64-unknown-linux-gnu.tar.gz"
	}
	requires {
		autoPatchelfHook
		libgcc.lib
	}
	install `
		install -Dm755 bat $out/bin/bat
		`
}
```

The first build looks up the newest release, takes the one file the pattern matches, and pins its version, address and SHA-256 in `nami.lock` next to the package file. From then on, `nami apply` builds that release every time, on any computer with the lock, without asking GitHub.

`nami upgrade` (or `nami apply --upgrade`) looks again. When there's a newer release, it moves the pin, and the change shows like any other upgrade, in its output and in `nami history`:

```text
bat-bin: 0.24.0 → 0.25.0 (release v0.25.0 of github.com/sharkdp/bat)
```

Without a network connection, or when GitHub's limit on lookups is reached, the pin stays where it is, and nami says so. `--locked` never looks anything up.

- Drafts are never taken, and prereleases only with `prerelease true`.
- The file must be one of the repo's own release downloads, and GitHub must give its SHA-256. The download is checked against it; one that doesn't match isn't used.
- The pattern must match exactly one file of the release. When it matches none or several, the build lists the release's files.
- For x86_64 and ARM computers both, give each kind of computer its own `github` and `asset` under `source`, as with the downloads above. A computer with no pin of its own takes the release the lock already has for the others.

A community package can follow its releases too. Its question before installing says where its downloads come from, and the release it's at is pinned in your own `nami.lock`.

## Package a .deb

For an app that's only in Ubuntu's archive or on its maker's site as a `.deb`, `nami package from-deb` writes the package file for you.

```sh
nami package from-deb dctrl-tools                 # Ubuntu's package, by name
nami package from-deb ./vendor-app_2.1_amd64.deb  # a file you have
```

```nami file="dctrl-tools/package.nami"
// dctrl-tools: Command-line tools to process Debian package information (https://github.com/ajkaijanaho/dctrl-tools)
// Ubuntu resolute's package, by `nami package from-deb dctrl-tools`.
// Check it, then: nami build ./dctrl-tools
package dctrl-tools {
	version 2.24-3build4
	source {
		url "https://archive.ubuntu.com/ubuntu/pool/main/d/dctrl-tools/dctrl-tools_2.24-3build4_amd64.deb"
		sha256 "f5e68c1d5ba11d2f5dea703b6830bfc85c3ae5fbcf61fcce0bae4c7d5d91bac8"
	}
}
// Programs: grep-aptavail, grep-available, grep-dctrl, grep-debtags, grep-status, join-dctrl, sort-dctrl, sync-available, tbl-dctrl
```

Each library the app links becomes a package in `requires`. Libraries it may open as it runs go in `runtime-requires`, and its programs and libraries find them there. What nami can't place is listed as `NOT FOUND in nixpkgs`, so read the file before you build it. `--release noble` looks in another Ubuntu release.

## Change a nixpkgs package

`extends` rebuilds one of nixpkgs' packages with your changes. Everything it depends on still comes ready-built.

```nami file="packages/jq-patched/package.nami"
from nixpkgs import jq

package jq-patched {
	extends jq
	patches [
		./nami-help.patch  // added to nixpkgs' own patches
	]
}
```

Lists such as `patches` and `requires` are added to nixpkgs' own, and `source` and the steps replace them. A new `version` and `source` isn't enough for Rust and Go packages, which also pin a hash of their dependencies.

## Replace a library everywhere

When a library has a security fix the catalog doesn't have yet, `replace` puts your fixed library into every package that uses it, and builds only the library.

```nami file="~/.config/nami/user.nami"
from nixpkgs import gimp

user ada {
	replace {
		libpng "./packages/libpng-fix"  // a package that extends libpng, with the patch
	}
	packages {
		gimp
	}
}
```

```text
libpng replaced in 1 package: gimp
```

The two libraries' versions must be the same length (`1.6.43` to `1.6.44`, not `1.6.9` to `1.6.10`), and nami refuses a library that's missing anything the old one had. When the catalog has the fix, take the line out and run `nami apply --upgrade`.

## Set up the program with its package

A `package.nami` can also say how its program is set up, with the keys every nami file has, such as `services` and `files`.

```nami
// packages/htop/package.nami: the catalog's htop, set up your way
package htop {
	files {
		/etc/htoprc `
			hide_threads=1
			`
	}
}
```

A package file with nothing to build is the catalog's program of the folder's name, or of what `extends` names, with its setup. `extends` can take a version after the name: `syncthing 2.1` is the newest 2.1.x the catalog has had, `syncthing 2.1.7` exactly that one, ready-built and pinned in `nami.lock`.

A folder your user.nami lists can also group packages. If it has `packages` and no `extends` and nothing to build, it installs what it lists and nothing more, so `./dev/db` never installs the catalog's `db`. To set up a program and add others beside it, name the program with `extends` or list it too.

```nami file="packages/syncthing/package.nami"
from nixpkgs import syncthing

package syncthing {
	extends syncthing 2.1
	services {
		syncthing.service
	}
}
```

A package file that changes the build (patches, flags, `requires`) can only rebuild the catalog's current version: with an older one, nami says so and asks you to drop the version or the changes.

On namiOS, all of a package's setup applies. On another Linux with systemd, such as Ubuntu or Fedora, a package system.nami lists also starts its services and writes its files: one in your own `packages/` folder, or a community package you installed. Its `groups` and the other keys that only namiOS sets up are left out, and `nami apply` names them. The setup nami has for programs such as `docker` and `steam` is for namiOS: elsewhere you get the program alone. On a Mac, a package's services run as launchd jobs and its files go in the Mac's `/etc` ([system.nami on a Mac](system-nami.md#on-a-mac)). Without systemd or launchd, services are left out too, with the reason.

### List other packages in a package

A package can list other packages under `packages`. Each one brings all of its setup, the same as a line in your file. So do the packages they list. Each package applies once. Packages that list each other in a circle are refused. Each is imported, as in any nami file ([user.nami](user-nami.md#import-packages-from-any-source)).

```nami file="packages/stack/package.nami"
from .. import {
	web
	api
}
from nixpkgs import git

package stack {
	packages {
		web  // the package in the folder web, beside this one
		api
		git  // the catalog's git
	}
}
```

A path in an import starts at the package's folder, so `from .. import web` is the folder beside it. A package from a repo imports that repo's packages by path and other repos' packages by address (`from github.com/ada/more import db`).

A community package that lists others asks before it installs. The question lists each one it brings with its effects.

## Fix a build that fails

nami prints the last lines of the build's output and where the whole log is.

```text
  | main.c:12:10: fatal error: zlib.h: No such file or directory
build failed (exit status: 2); full log: /nami/cache/logs/...-zcat-lite-0.1.0.log
```

Here zlib is missing from `requires`. `nami build -K` keeps the build folder so you can look inside, and `NAMI_BUILD_DEBUG=1` logs every command. Builds have no network and see only what they depend on; inside Docker they need `--privileged`.

## Keep your packages

Put package files in your [config repo](config-repos.md) under `packages/`, in a project next to its project.nami, or in a public repository that [shares them](projects.md#share-a-tool-from-a-project). `nami upgrade` builds them again. To build once and install everywhere, see [Share builds](share-builds.md).

## Install a community package

Besides nixpkgs (the catalog), Flathub, [Homebrew's formulae and casks](install.md#homebrew-on-linux), [the AUR](aur.md) and [language registries](language-tools.md), packages come from people who publish their package files on GitHub: **community packages**. `nami search` lists them all, each with where it's from, and with what it does besides installing its program when it does more: `service`, `system files`, `shell init`, `builds`. Community packages are tested automatically, but nobody at nami reviews them.

```sh
nami search syncthing
```

```text
  syncthing      2.1.7  Syncthing Web UI: Opens Syncthing's Web UI in the default browser  nixpkgs
  syncthingtray  2.1.7  Syncthing Tray: Tray application for Syncthing  nixpkgs
  syncthing      2.1.7  Syncthing, run for you: your folders kep…  github · ada/nami-packages ★128 · service · system files
github: a community package, from someone's GitHub repo; tested automatically, not reviewed by nami
```

`nami search --source community` shows them alone. Install one by its folder's address. A package that does more than install its program says exactly what, and asks first. A community package's answer is No unless you type yes:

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
Goes into system.nami, for everyone on this computer
Install syncthing from ada/nami-packages? [y/N]
```

```nami file="/etc/nami/system.nami" diff
  from nixpkgs import firefox
+ from github.com/ada/nami-packages import syncthing

  system {
  	packages {
  		firefox
+ 		syncthing
  	}
  }
```

The effects list every key the package sets up: programs made setuid root (`setuid`), login (PAM) rules word for word, units it keeps off, environment variables, boot and kernel options, drivers, other packages it installs, and the file each `source` copies from. A key nami has no line for is still named. When you already have the program from another source, the question says whether the package sets up that one or installs its own beside it. It also names each file of yours the package replaces: yours is kept as `<file>.nami-backup` and comes back when you remove the package. A package from a repo takes its files' `source` from its own folder, never from elsewhere on the computer.

nami installs the commit you were shown and pins it in `nami.lock` ([sets from a repo](config-repos.md#build-on-someone-elses-set) are pinned the same way). "Tested automatically" is said only of the commit the community list tested. `nami layers --update` moves the pin. When the new commit sets up something else, it lists what changes and asks first; outside a terminal, the pin stays.

`nami package show <name or address>` and `nami info` list the same effects without installing anything. `--yes` skips the question in scripts. `nami package fork --system` asks the same question before copying a package into the computer's own folder. A package that only installs its program installs without a question. `nami remove` lists what goes with a package: its units stopped and removed, its files and groups removed.

## Make a copy to change

To change someone else's package, make a copy of your own. There are three ways to make one.

**In your packages/ folder.** `nami package fork` copies the package into your own `packages/` folder (your config repo's, or `~/.config/nami/packages`). Your file then lists the copy in place of the original:

```sh
nami package fork github:ada/nami-packages/packages/syncthing
```

```nami file="~/.config/nami/packages/syncthing/package.nami"
// Syncthing, run for you: your folders kept in sync between your computers.
from nixpkgs import syncthing

package syncthing {
	forked-from github:ada/nami-packages/packages/syncthing@1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d
	extends syncthing 2.1
}
```

The `forked-from` line names the original and the commit it was copied at. A catalog package works too: `nami package fork jq` writes a package file that extends jq, for setup steps of your own, a patch or a flag. With `--system`, system.nami lists the copy, for everyone on the computer.

**In your GitHub repo.** `nami package fork --github` puts the copy in a repo of yours on GitHub:

```sh
nami package fork --github github:ada/nami-packages/packages/syncthing
```

It needs GitHub's `gh` command, logged in. Without it, nami says what to run (`nami try gh`, then `gh auth login`) and changes nothing. The copy goes into `<you>/nami-packages`, which nami makes, public with a short README, when you have none. `--github=<repo>` picks another repo. nami commits `packages/syncthing/`, with its checks.nami and the `forked-from` line, under your git name and pushes it. Your file then lists the copy, pinned to that commit in nami.lock:

```nami file="~/.config/nami/user.nami" diff
- from github.com/ada/nami-packages import syncthing
+ from github.com/<you>/nami-packages import syncthing

  user ada {
  	packages {
  		syncthing
  	}
  }
```

Change the copy on GitHub, then run `nami layers --update`: it moves the pin to your newer commit. With `--system`, run it without sudo: gh and git run as you, and an administrator's password lets nami change system.nami.

**A whole repo, forked on GitHub.** Fork the repo on github.com, then install the package from your fork:

```sh
nami install github:<you>/nami-packages/packages/syncthing
```

A fork made this way has no `forked-from` line. GitHub's **Sync fork** button takes in the original's changes. `nami package diff` works with the first two ways.

**See what changed, and take it in.** `nami package diff syncthing` shows what changed in the original since you copied it, file by file. `nami package diff syncthing --apply` takes those changes into your copy:

- Each file is merged from three versions: the original at the commit on the `forked-from` line, the original now, and your copy. A line only the original changed gets its change. A line only you changed stays yours.
- The `forked-from` line moves to the original's newest commit.
- A copy in your GitHub repo is committed and pushed. nami.lock then pins the new commit.

When you and the original changed the same lines, nami writes both versions between markers and stops:

```text
<<<<<<< your copy
	extends syncthing 2.1
=======
	extends syncthing 2.2
>>>>>>> github:ada/nami-packages/packages/syncthing@4f1c2a9b8d7e
```

Keep the lines you want and delete the markers. For a copy in your GitHub repo, run `nami package diff syncthing --apply` again: it commits and pushes the fixed files. A copy of a catalog package gets the catalog's new versions through `extends`, so `--apply` only moves its `forked-from` line.

**Publish your copy.** To list your copy for everyone, publish it: see [Publish your packages](#publish-your-packages). On namios.dev/packages and in `nami search`, a copy shows which package it came from.

## See how a package is built

Where a build goes in `/nix/store` is a hash of everything that goes into it: its sources, what it needs, its commands and variables. That's its build plan. `--plan` shows it and builds nothing:

```sh
nami build ./hello --plan
```

It says what the build becomes, where its sources are from and what it's built with. If you've built the package before, it also says what changed since.

```sh
nami build ./hello --plan --json > hello.json   # the whole plan, as a file
nami build hello.json                           # build it, here or on another computer
nami build ./hello --compare hello.json         # what's different
nami build ./hello --check                      # build it again: does the same come out?
```

A plan file has the address and sha256 of each source, so another computer gets the same files and the same path. A plan that was changed by hand is refused. Parts made on your computer, like a source folder, aren't in it: share those with `nami push`.

`--check` compares file by file with what's in the store, and changes nothing there.

## Publish your packages

To list your packages for everyone, put their package files in a public GitHub repo, each in a folder of its own under `packages/`:

```text
packages/
  syncthing/
    package.nami
    checks.nami   # optional: commands that show it works
```

Then add the topic `nami-packages` to the repo (on GitHub, the gear next to **About**). Once a day, nami's list finds repos with that topic and tests each package:

- it reads its package.nami as `nami check` does;
- it builds what the package builds, in nami's sandbox;
- it runs the commands in its checks.nami in nami's sandbox, as nobody and without the network, with what it built on the `PATH` and a shell's basic commands besides: bash, coreutils, grep, sed, awk, find, diff and which. A package that sets something up (services, files, shell lines) is checked on a computer it has set up instead, so its checks aren't run here.

A package that passes shows up in `nami search`, on [namios.dev/packages](https://namios.dev/packages) and in the nami app as a community package, with your repo's name, stars and licence, and what it does. One that fails is left out until a new commit fixes it. The first comment lines of package.nami are its description. A copy made with `nami package fork` says which package it came from, and the original shows how many copies it has.
