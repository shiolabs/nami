---
title: "Custom packages"
description: "Package files (package.nami): building, configuring, installing, forking and publishing packages."
---

## Build a program from source

A package is a package file, `package.nami`, in a folder of its own. nami builds it with nixpkgs' standard build, in a sandbox.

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

The standard build runs `./configure && make && make install`, which is all hello needs. The same file always gives the same result, so a second build does nothing.

## Write a package file from a link

`nami package from-url` generates a package file from a GitHub, GitLab or Codeberg repository (its latest release, or its newest tag), a release's page, or any tarball or zip. It supports Rust, Go, Python and Node.js projects, and projects built with Meson, CMake, `configure` or `make`.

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

nami finds the project's libraries in the catalog and lists them in the package file. The download's hash is recorded in `nami.lock` next to it.

| Command | Effect |
|---|---|
| `nami package new <folder>` | Generates a package file for local source code. |
| `nami package update ./hexyl` | Moves a package file to the project's newest release. |

## Install your package

`nami install` takes the package's folder and builds the package if needed.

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

Any nami file can import the folder the same way. The import selects the source: `from ./packages import hello` is your package, `from nixpkgs import hello` the catalog's.

## Check a download's hash

Each download has a `sha256`. A mismatch stops the build and prints the actual hash.

```sh
sha256sum hello-2.12.1.tar.gz     # or put in any 64 hex digits and copy the real one from the error
```

`source ./src` uses a folder next to the package file and needs no hash.

## Add libraries and build tools

`requires` lists libraries and build tools. Listing `cmake` or `meson` selects that build system.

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

An entry is a catalog name, one output of a package (`libgcc.lib`; `nami info` lists them), or another package's folder. Only the dependencies the result uses at runtime are installed with it: CMake is not.

## Change a build step

The standard build runs unpack, patch, configure, build, check, install and fixup. `unpack`, `configure`, `build`, `check` and `install` replace the step of that name.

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

`configure-flags`, `meson-flags`, `build`, `check` and `build-environment` work the same way; [Options](https://namios.dev/docs/reference/options) lists each. `build-environment` applies only to the build. `environment` sets the program's environment at runtime.

## Package a prebuilt program

Prebuilt programs usually look for their libraries in `/usr/lib`. `autoPatchelfHook` points them at the libraries in `requires` instead.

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

If a library is missing, the build names it (`could not satisfy dependency libfoo.so.1`). Find its package with `nami search` and add it to `requires`. The [vscode example](https://namios.dev/docs/reference/examples#packages-vscode) is a complete one.

A prebuilt program supports one processor type. For both x86_64 and ARM, list a download for each under `source`. Each computer builds from its own; on an unlisted one, the build prints an error.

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

`version latest` follows a program's GitHub releases, without a version or hash in the file. It works on Linux only: a Mac does not build packages from source. `source` names the repo and the file of each release to use. `*` matches any text, such as the version in the file name.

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

The first build finds the newest release, takes the one file the pattern matches, and pins its version, address and SHA-256 in `nami.lock` next to the package file. After that, `nami apply` builds that release on any computer with the lock file, without contacting GitHub.

`nami upgrade` (or `nami apply --upgrade`) checks for a newer release and moves the pin. The update appears in its output and in `nami history`:

```text
bat-bin: 0.24.0 → 0.25.0 (release v0.25.0 of github.com/sharkdp/bat)
```

Without a network connection, or when GitHub's lookup limit is reached, the pin is unchanged and nami prints a message. `--locked` never looks anything up.

- Drafts are never used; prereleases only with `prerelease true`.
- The file must be one of the repo's own release downloads, and GitHub must provide its SHA-256. A download that does not match is not used.
- The pattern must match exactly one file of the release. If it matches none or several, the build lists the release's files.
- For both x86_64 and ARM, give each its own `github` and `asset` under `source`, as with the downloads above. A computer without a pin of its own uses the release the lock file already has for the others.

A community package can also follow its releases. The question before installation shows where its downloads come from. Its release is pinned in your own `nami.lock`.

## Package a .deb

`nami package from-deb` generates a package file from a `.deb`, from Ubuntu's archive or a vendor's site.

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

Each library the app links becomes a package in `requires`. Libraries it may open at runtime go in `runtime-requires`, where its programs and libraries find them. Dependencies nami cannot match are listed as `NOT FOUND in nixpkgs`: read the file before building it. `--release noble` searches another Ubuntu release.

## Change a nixpkgs package

`extends` rebuilds a nixpkgs package with modifications. Its dependencies are still downloaded ready-built.

```nami file="packages/jq-patched/package.nami"
from nixpkgs import jq

package jq-patched {
	extends jq
	patches [
		./nami-help.patch  // added to nixpkgs' own patches
	]
}
```

Lists such as `patches` and `requires` are added to nixpkgs' own. `source` and the build steps replace them. For Rust and Go packages, a new `version` and `source` is not enough, because they also pin a hash of their dependencies.

## Replace a library everywhere

`replace` substitutes your build of a library in every package that uses it, for example for a security fix the catalog does not have yet. Only the library is built.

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

The two versions must have the same length (`1.6.43` to `1.6.44`, not `1.6.9` to `1.6.10`). nami refuses a library that lacks anything the old one had. When the catalog has the fix, remove the line and run `nami apply --upgrade`.

## Set up the program with its package

A `package.nami` can also configure its program, with the keys other nami files have, such as `services` and `files`.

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

A package file with nothing to build is the catalog's program of the folder's name, or of the name in `extends`, with its setup. `extends` accepts a version after the name: `syncthing 2.1` is the newest 2.1.x the catalog has had, `syncthing 2.1.7` exactly that one, ready-built and pinned in `nami.lock`.

A package can also be a group. With `packages`, no `extends` and nothing to build, a folder user.nami lists installs only what it lists, so `./dev/db` never installs the catalog's `db`. To configure a program and add others, name the program with `extends` or list it too.

```nami file="packages/syncthing/package.nami"
from nixpkgs import syncthing

package syncthing {
	extends syncthing 2.1
	services {
		syncthing.service
	}
}
```

A package file that changes the build (patches, flags, `requires`) can only rebuild the catalog's current version. With an older one, nami prints an error that asks to remove the version or the changes.

What nami applies of a package's setup depends on the system:

| System | Applied |
|---|---|
| namiOS | All of it. |
| Other Linux with systemd | Services and files of a package system.nami lists: one in your own `packages/` folder, or an installed community package. `groups` and other namiOS-only keys are skipped, and `nami apply` names them. nami's own setup for programs such as `docker` and `steam` is for namiOS: elsewhere only the program is installed. |
| macOS | Services run as launchd jobs, and files go in the Mac's `/etc` ([system.nami on a Mac](system-nami.md#macos)). |
| No systemd or launchd | Services are skipped too, and nami prints the reason. |

### List other packages in a package

`packages` in a package lists further packages. Each is installed with all of its setup, including the packages it lists. Each package applies once. Circular lists are an error. Each name needs an import, as in any nami file ([user.nami](user-nami.md#package-sources)).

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

A path in an import is relative to the package's folder: `from .. import web` is the folder beside it. A package in a repo imports that repo's packages by path and other repos' packages by address (`from github.com/ada/more import db`).

A community package that lists others asks before it installs. The question lists each one with its effects.

## Debug a failed build

nami prints the last lines of the build's output and the path of the full log.

```text
  | main.c:12:10: fatal error: zlib.h: No such file or directory
build failed (exit status: 2); full log: /nami/cache/logs/...-zcat-lite-0.1.0.log
```

In this example, zlib is missing from `requires`.

- `nami build -K` keeps the build folder for inspection.
- `NAMI_BUILD_DEBUG=1` logs every command.
- Builds have no network and see only their dependencies. Inside Docker they need `--privileged`.

## Store your packages

Package files can be stored in your [config repo](config-repos.md) under `packages/`, in a project next to its project.nami, or in a public repository that [shares them](projects.md#provide-packages). `nami upgrade` rebuilds them. To build once and install on several computers, see [Share builds](share-builds.md).

## Install a community package

Community packages are package files that people publish on GitHub. They are one source beside nixpkgs (the catalog), Flathub, [Homebrew's formulae and casks](install.md#homebrew-on-linux), [the AUR](aur.md) and [language registries](language-tools.md). They are tested automatically but not reviewed by nami. `nami search` lists packages from all sources, each with its source and any effects beyond installing the program: `service`, `system files`, `shell init`, `builds`.

```sh
nami search syncthing
```

```text
  syncthing      2.1.7  Syncthing Web UI: Opens Syncthing's Web UI in the default browser  nixpkgs
  syncthingtray  2.1.7  Syncthing Tray: Tray application for Syncthing  nixpkgs
  syncthing      2.1.7  Syncthing, run for you: your folders kep…  github · ada/nami-packages ★128 · service · system files
github: a community package, from someone's GitHub repo; tested automatically, not reviewed by nami
```

`nami search --source community` lists only community packages. A package is installed by its folder's address. If it does more than install its program, nami lists the effects and asks first. For a community package, the default answer is No:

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

The effects list every key the package sets up: programs made setuid root (`setuid`), login (PAM) rules word for word, units it keeps disabled, environment variables, boot and kernel options, drivers, other packages it installs, and the file each `source` copies from. A key without a description of its own is still named. The question also covers these cases:

- If the program is already installed from another source, it states whether the package configures that one or installs its own beside it.
- It names each of your files the package replaces. The original is kept as `<file>.nami-backup` and restored when the package is removed.

A package from a repo takes its files' `source` only from its own folder, never from elsewhere on the computer.

nami installs the commit it showed and pins it in `nami.lock`, as with [sets from a repo](config-repos.md#remote-sets). "Tested automatically" refers only to the commit the community list tested. `nami layers --update` moves the pin. If the new commit sets up something else, nami lists the changes and asks first; without a terminal, the pin is unchanged.

| Command | Effect |
|---|---|
| `nami package show <name or address>`, `nami info` | List the same effects without installing. |
| `--yes` | Skips the question in scripts. |
| `nami package fork --system` | Asks the same question before copying a package into the computer's own folder. |
| `nami remove` | Lists what is removed with a package: its units are stopped and removed, its files and groups removed. |

A package that only installs its program installs without a question.

## Fork a package

A fork is your own copy of a package, to change. There are three ways to make one.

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

The `forked-from` line names the original and the commit it was copied at. A catalog package can be forked too: `nami package fork jq` writes a package file that extends jq, for your own setup, a patch or a flag. With `--system`, system.nami lists the copy, for everyone on the computer.

**In your GitHub repo.** `nami package fork --github` places the copy in your own GitHub repo:

```sh
nami package fork --github github:ada/nami-packages/packages/syncthing
```

It requires GitHub's `gh` command, logged in. Otherwise nami prints the commands to run (`nami try gh`, then `gh auth login`) and changes nothing. The copy goes into `<you>/nami-packages`; if that repo does not exist, nami creates it, public with a short README. `--github=<repo>` selects another repo. nami commits `packages/syncthing/`, with its checks.nami and the `forked-from` line, under your git name and pushes it. Your file then lists the copy, pinned to that commit in nami.lock:

```nami file="~/.config/nami/user.nami" diff
- from github.com/ada/nami-packages import syncthing
+ from github.com/<you>/nami-packages import syncthing

  user ada {
  	packages {
  		syncthing
  	}
  }
```

After changing the copy on GitHub, run `nami layers --update` to move the pin to the newer commit. Run `--system` without sudo: gh and git run as you, and an administrator's password lets nami change system.nami.

**A whole repo, forked on GitHub.** Fork the repo on github.com, then install the package from the fork:

```sh
nami install github:<you>/nami-packages/packages/syncthing
```

A fork made this way has no `forked-from` line, so `nami package diff` does not work with it. GitHub's **Sync fork** button merges the original's changes.

**Merge changes from the original.** `nami package diff syncthing` shows what changed in the original since it was copied, file by file. `nami package diff syncthing --apply` merges those changes into your copy:

- Each file is a three-way merge: the original at the commit on the `forked-from` line, the original now, and your copy. A line only the original changed is updated. A line only you changed is kept.
- The `forked-from` line moves to the original's newest commit.
- A copy in your GitHub repo is committed and pushed. nami.lock pins the new commit.

If both changed the same lines, nami writes both versions between markers and stops:

```text
<<<<<<< your copy
	extends syncthing 2.1
=======
	extends syncthing 2.2
>>>>>>> github:ada/nami-packages/packages/syncthing@4f1c2a9b8d7e
```

Keep the lines you want and delete the markers. For a copy in your GitHub repo, run `nami package diff syncthing --apply` again to commit and push the fixed files. A copy of a catalog package gets the catalog's new versions through `extends`, so `--apply` only moves its `forked-from` line.

**Publish your copy.** See [Publish your packages](#publish-your-packages). On namios.dev/packages and in `nami search`, a copy shows which package it came from.

## Build plans

A build plan lists every input of a build: its sources, dependencies, commands and variables. The build's path in `/nix/store` is a hash of the plan. `--plan` shows the plan and builds nothing:

```sh
nami build ./hello --plan
```

The output names the resulting path, the origin of the sources and the build dependencies. If the package was built before, it also lists the changes since.

```sh
nami build ./hello --plan --json > hello.json   # the whole plan, as a file
nami build hello.json                           # build it, here or on another computer
nami build ./hello --compare hello.json         # what's different
nami build ./hello --check                      # build it again: does the same come out?
```

A plan file contains the address and sha256 of each source, so another computer gets the same files and the same path. A plan edited by hand is refused. Parts made on your computer, such as a source folder, are not included: share those with `nami push`.

`--check` compares the new build file by file with the one in the store, which it does not change.

## Publish your packages

Community packages are published from a public GitHub repo, with each package file in a folder of its own under `packages/`:

```text
packages/
  syncthing/
    package.nami
    checks.nami   # optional: commands that show it works
```

Add the topic `nami-packages` to the repo (on GitHub, the gear next to **About**). Once a day, nami's list finds repos with that topic and tests each package:

- It validates package.nami as `nami check` does.
- It builds the package in nami's sandbox.
- It runs the commands in checks.nami in nami's sandbox, as the user nobody and without network. The `PATH` has the build output and bash, coreutils, grep, sed, awk, find, diff and which. For a package that sets something up (services, files, shell lines), the checks require a computer it has set up and are not run here.

A package that passes is listed in `nami search`, on [namios.dev/packages](https://namios.dev/packages) and in the nami app as a community package, with the repo's name, stars and licence, and its effects. One that fails is left out until a new commit fixes it. The first comment lines of package.nami are its description. A copy made with `nami package fork` names the package it came from, and the original shows how many copies it has.
