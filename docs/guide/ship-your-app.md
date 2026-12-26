---
title: "Ship your app"
description: "Bundles: a program and its dependencies in one file for Ubuntu, Fedora, Debian, Arch, openSUSE and other distributions."
---

[nami bundle](https://namios.dev/bundle) has a summary of bundles.

## Bundle your project

`nami bundle .` builds the project in the current folder and writes a bundle: one file with the program and all its dependencies, including glibc.

```sh
cd myapp
nami bundle .
```

```text
project: Rust (Cargo.toml)
  name     myapp  (Cargo.toml)
  version  0.3.1  (Cargo.toml)
  program  bin/myapp
✓ myapp-x86_64 · 25 MB · runs on any Linux distribution (x86_64, glibc)
  101 MB unpacked · 38 parts · hash badc59ad9c245cb409a5e2e50056294fdd15098be6f2f510a514d91e4dbe049b

  Test it on 7 distributions: nami bundle --test ./myapp-x86_64
  Publish it, with updates: nami bundle . --update-url <where> --publish-dir release/
```

nami builds the project with the tools `nami run` provides, so none of them need to be installed. A folder of prebuilt programs is bundled without changes.

| Project | Detected by | Program |
|---|---|---|
| Rust | `Cargo.toml` | the program cargo builds |
| Go | `go.mod` | its `package main` |
| C, C++ | `meson.build`, `CMakeLists.txt` | what the build installs |
| Python | `pyproject.toml` | an entry point from `[project.scripts]` or `[project.gui-scripts]` |
| Node.js | `package.json` | its `bin`, on Node.js |
| Electron | `package.json` with `electron` | its `main`, on Electron |
| Zig | `build.zig` | what `zig build` installs |
| Flutter | `pubspec.yaml` and `linux/` | `flutter build linux`'s app |
| .NET | a `.csproj` or `.fsproj` | `dotnet publish`'s app, on .NET |

## Bundle a Python, Node.js or .NET app

nami selects the version the project asks for from the catalog: `requires-python`, `engines.node`, the `electron` version in the dependencies, `minimum_zig_version` or `TargetFramework`.

```sh
cd myapp
nami bundle .
```

```text
project: Python (pyproject.toml)
  name     myapp  (pyproject.toml)
  version  1.2.0  (pyproject.toml)
  runs     myapp = myapp.cli:main  ([project.scripts])
  python   3.14  (requires-python >=3.11)
  program  bin/myapp
```

The bundle contains the interpreter or runtime and the app's dependencies from PyPI or npm, as pinned by the lock file (`uv.lock`, `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`). A Node.js or Electron app gets its `dependencies`, not its `devDependencies`. An app from `gui-scripts`, Electron or Flutter gets an app menu entry.

If the project's files have no place for an icon, set it in `[tool.nami]` in `pyproject.toml`, or in `"nami"` in `package.json`. An electron-builder icon is used too.

```toml file="pyproject.toml"
[tool.nami]
icon = "assets/myapp.svg"
```

## Test on other distributions

`--test` runs the bundle on Ubuntu 20.04 and 24.04, Debian 12, Fedora, Arch, openSUSE Tumbleweed and Linux Mint, each in a clean container. An app with a window is started under X11, and nami checks that its window opens and draws.

```sh
nami bundle . --test                  # bundle it, then test it
nami bundle --test myapp-x86_64       # test a bundle you made before
```

```text
Testing myapp 0.5.0 on 7 distributions, each in a clean container (an app: its window, under X11 (Xvfb))
   Distribution                    glibc  Starts  Window  Draws  First start
✓  Ubuntu 20.04.6 LTS              2.31   ✓       ✓       ✓      6.5 s
✓  Ubuntu 24.04.5 LTS              2.39   ✓       ✓       ✓      6.5 s
✓  Debian GNU/Linux 12 (bookworm)  2.36   ✓       ✓       ✓      6.6 s
✓  Fedora Linux 45                 2.44   ✓       ✓       ✓      6.6 s
✓  Arch Linux                      2.44   ✓       ✓       ✓      6.4 s
✓  openSUSE Tumbleweed             2.44   ✓       ✓       ✓      6.7 s
✓  Linux Mint 22.3                 2.39   ✓       ✓       ✓      6.5 s

✓ myapp 0.5.0 runs on all 7 distributions
  The 7 test images are kept for next time · 6.0 GB in podman's storage · podman image ls 'nami-bundle-test-*' lists them
```

Testing requires podman, which runs without root: `nami install podman`. The first test downloads each distribution and keeps it; later tests start in seconds. A command-line program is run with `--version`.

| Option | Effect |
|---|---|
| `--test-args` | Runs the program with other arguments. |
| `--test-on ubuntu:20.04,fedora` | Selects distributions. |
| `--json` | Prints the results as JSON. |

## Run a bundle

A bundle runs on any x86_64 distribution with glibc, from Ubuntu 20.04 to current ones, without nami, Nix or root.

```sh
chmod +x myapp-x86_64 && ./myapp-x86_64
```

Only what must match the computer comes from it: the graphics driver, fonts, locale and certificates. A downloaded file is not executable; [the install line](#install-line) sets the permission.

The first time an app with a window starts, it asks once whether to add itself to the person's apps, and names its developer:

```text
Add Myapp to your apps?
Myapp by Ada Lovelace. Updates are signed by Ada Lovelace (key 3F2A 9C01 5B7E 22D4).
                                                              [Not Now]  [Add]
```

It asks with a notification, or with a dialog where the desktop's notifications have no buttons. The app starts at once in both cases. A command-line tool never asks.

## Other inputs

`nami bundle` also accepts a package folder, a catalog package, a program or a release tarball.

```sh
nami bundle ./packages/myapp                # a package folder
nami bundle jq                              # a package from the catalog
nami bundle ./target/release/myapp          # a program you built
nami bundle myapp-1.0-linux-x86_64.tar.gz   # a release tarball
```

## Set the name, icon and menu entry

nami takes the name and version from the project's files or the newest git tag, and the icon and app menu entry from the build or a `.desktop` file in the repo. `project.nami` sets what nami cannot detect.

```nami file="project.nami"
project myapp {
	bundle {
		name "myapp"
		version "1.2.0"
		program "myapp"
		icon "assets/myapp.svg"
		desktop "assets/myapp.desktop"
	}
}
```

`--name`, `--app-version`, `--program`, `--icon` and `--desktop-file` set the same for one run.

## Set the build command

For a Makefile, autotools or a script, `build` sets the build command. It must install into `$DESTDIR$PREFIX`, or `output` must name the program.

```nami file="project.nami"
from nixpkgs import gnumake

project myapp {
	packages {
		gnumake
	}
	bundle {
		build "make install PREFIX=$PREFIX DESTDIR=$DESTDIR"
	}
}
```

With a script, use `build "./build.sh --release"` and `output "dist/myapp"`.

## Publish from GitHub

`nami-bundle-action` bundles the project in a release workflow and uploads the file to the release.

```yaml file=".github/workflows/release.yml"
name: Release
on:
  push:
    tags: ['v*']
permissions:
  contents: write
jobs:
  linux:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0       # so the version comes from the tag
      - uses: shiolabs/nami/action@main
```

When a tag such as `v1.2.0` is pushed, its release gets `myapp-x86_64` and a `.sha256` file. The name has no version, so `https://github.com/ada/myapp/releases/latest/download/myapp-x86_64` always points to the newest. The action also accepts `path`, `what`, `args`, `appimage: true` and `thin: true` under `with`.

To test the bundle in the same run, give the action an `id` and add a step after it. GitHub's Ubuntu runners include podman.

```yaml
      - uses: shiolabs/nami/action@main
        id: bundle
      - run: nami bundle --test ${{ steps.bundle.outputs.bundle }}
```

## Automatic updates

`--update-url` makes a bundle update itself from a GitHub release or any web server.

```sh
nami bundle . --update-url github:ada/myapp --publish-dir release/
gh release create v1.1 release/*
```

Upload everything in `release/` with every release. Installed copies download only the parts that changed. A bundle checks once a day, accepts only an update signed with your key, and switches to it at its next start.

### Patches

For a changed part, a copy can download only the difference from the version it has and rebuild the part from it. `--publish-dir` creates these patches against the previous release, which it finds at the `--update-url`:

```sh
$ nami bundle . --update-url github:ada/myapp --publish-dir release/
since 1.1.0: 3 of its 38 parts changed; 3 of them as patches, 1.2 MiB in place of 2.6 MiB
```

The patches are the `.patch.zst` files in `release/`. Upload them with the rest.

The daily check runs in the background and always uses patches, which download the least. When a person waits for an update (`--nami-bundle-update`, the install line, or Settings), the copy measures the connection and takes the faster option: patches on a slow connection, whole parts on a fast one. For example, FeatherPad 1.6.3 to 1.6.4 needs 72 MiB of patches in place of 139 MiB of parts.

A copy checks each part rebuilt from a patch against the signed release, and downloads the whole part if the patch cannot be used. Copies made with an older nami download whole parts.

If the previous release is not online, or is stored elsewhere, `--previous` names its bundle file, the folder it was published from, or its URL.

```sh
nami bundle . --update-url github:ada/myapp --publish-dir release/ --previous myapp-1.1.0-x86_64
```

## Signing key

The first `--update-url` creates your key, `~/.config/nami/bundle-signing.key`. Back it up and keep it secret: without it you cannot update installed bundles, while anyone who has it can.

```sh
gh secret set NAMI_BUNDLE_SIGNING_KEY < ~/.config/nami/bundle-signing.key
```

```yaml
# a step in your release workflow
- run: nami bundle . --update-url github:${{ github.repository }} --publish-dir release
  env:
    NAMI_BUNDLE_SIGNING_KEY: ${{ secrets.NAMI_BUNDLE_SIGNING_KEY }}
```

In CI without a key, `nami bundle --update-url` stops with an error, because a key created there would be lost.

### Key rotation

`--rotate-key` replaces the key. It requires the old key, which signs the new one. Installed copies follow the handover automatically.

```sh
nami bundle --rotate-key
gh secret set NAMI_BUNDLE_SIGNING_KEY < ~/.config/nami/bundle-signing.key
```

```text
fingerprint: 81C0 77AB 0F12 9D3E 4A6B 0C55 E1D2 7F90 (was 3F2A 9C01 5B7E 22D4 8A10 C3F9 0E6B 7D21)
```

The next release is signed with the new key and contains the handover. Installed copies update to it, new downloads and the install line use it, and a `user.nami` that names the old key is updated to the new one. The old key is kept as `~/.config/nami/bundle-signing-<its name>.key`.

If the old key is lost, the handover cannot be signed: installed copies refuse the new key like any other unknown key.

## Install line

`--publish-dir` also writes `nami-install.sh`, the script behind a one-line install command. nami prints the line:

```sh
nami bundle . --update-url github:ada/myapp --publish-dir release/
```

```text
✓ release/ is ready to publish · upload every file in it to https://github.com/ada/myapp/releases/latest/download
  People install it with: curl -fsSL https://github.com/ada/myapp/releases/latest/download/nami-install.sh | sh
  A Download for Linux button for your page: release/nami-download-button.html
```

The script downloads the bundle over HTTPS, checks it against the SHA-256 of that release, installs it in `~/.local/bin` and adds it to the app menu. Run again, it makes the installed copy update itself, which accepts only an update signed with the key it trusts. If nami is on the computer, the app is also added to the person's `user.nami`.

`release/` also gets `nami-download-button.html`: a styled Download for Linux button and the install line, to paste into a web page.

## Developer name

`developer` adds your name to the bundle beside your key. It appears on the first start, in `--nami-bundle-info`, and on namiOS's install page.

```nami file="project.nami"
project myapp {
	bundle {
		developer "Ada Lovelace"
	}
}
```

`--developer "Ada Lovelace"` sets it for one run. nami does not take it from git, because the last commit's author is often someone else.

```sh
./myapp-x86_64 --nami-bundle-info
```

```text
developer: Ada Lovelace
signed:   updates are signed by Ada Lovelace (key 3F2A 9C01 5B7E 22D4), the key you trust for it
sandbox:  Runs in a sandbox: it can use the network and your Documents folder.
```

The computer trusts the key the first time the app runs or is installed. An update, or a new download of the same app, signed with another key is refused:

```text
myapp is signed with another key (81C0 77AB 0F12 9D3E) than the one you trusted before (3F2A 9C01 5B7E 22D4). It may not be from Ada Lovelace, so it wasn't installed.
```

A new key therefore cannot take over installed copies without a [key rotation](#key-rotation). A person who knows that the developer changed the key can trust the new one with the install line's `| sh -s -- --trust` or the new copy's `--nami-bundle-trust`.

## Sandbox

`sandbox` lists what the app may use. The app then runs inside bubblewrap, on computers that have it, with access to nothing else of the person's.

```nami file="project.nami"
project myapp {
	bundle {
		sandbox {
			network true
			files {
				documents
				downloads
			}
			devices {
				gpu
				audio
			}
		}
	}
}
```

For one run: `nami bundle . --sandbox network,documents,downloads,gpu,audio`. `--sandbox` alone grants nothing beyond the window.

| Key | Values |
|---|---|
| `network` | `true` or `false` |
| `files` | `documents`, `downloads`, `music`, `pictures`, `videos`, `desktop`, `home` |
| `devices` | `gpu`, `audio`, `camera` |

The app always has its window, the system's files read-only, the person's theme and fonts, the files it is opened with, and a home of its own in `~/.local/share/nami-bundle/sandbox/<app>`. If the computer has xdg-dbus-proxy (included with Flatpak), the app can use the desktop's portals, so its Open and Save dialogs reach any file the person picks.

Without bubblewrap, the app runs unsandboxed and reports it once. With `NAMI_BUNDLE_SANDBOX=require`, it does not run in that case. namiOS's install page shows which applies:

```text
Runs in a sandbox: it can use the network and your Documents folder.
Not sandboxed: it can use everything you can.
```

## Thin bundles

`--thin` leaves out every part cache.nixos.org has. The bundle downloads those on its first start.

```sh
nami bundle jq --thin     # 3.4 MiB instead of 10.4
```

Each part is checked against the hash the bundle names. A thin bundle needs the network on its first start; a full one works offline.

## ARM bundles

`--arch aarch64` makes a bundle for ARM computers, such as a Raspberry Pi 4 or 5 with a 64-bit system, from a catalog package. Nothing is compiled: the ARM build comes from cache.nixos.org.

```sh
nami bundle jq --arch aarch64     # writes jq-aarch64
```

A project is built for the computer nami runs on. For ARM, bundle it on an ARM computer or on GitHub's `ubuntu-24.04-arm` runner. A bundle started on the wrong processor prints an error.

## Bundle options

A bundle's own options start with `--nami-bundle-`, to avoid conflicts with the program's.

```sh
./myapp-x86_64 --nami-bundle-info        # name, version, who made it, its sandbox, where it updates from
./myapp-x86_64 --nami-bundle-install     # add it to the app menu
./myapp-x86_64 --nami-bundle-verify      # check every part against its hash
./myapp-x86_64 --nami-bundle-updates off # stop it updating itself
```

| Option | Effect |
|---|---|
| `--nami-bundle-gl` | Prints the graphics driver it uses. |
| `--nami-bundle-clean` | Removes parts no bundle needs any more. |
| `NAMI_BUNDLE_ASK=0` | Turns off the question about adding it to the apps. |

With nami on the computer, an installed bundle is added to the person's `user.nami`:

```nami file="~/.config/nami/user.nami" diff
  from nixpkgs import firefox

  user ada {
  	packages {
  		firefox
+ 		bundle:github:ada/myapp {
+ 			key "3F2A 9C01 5B7E 22D4 8A10 C3F9 0E6B 7D21"
+ 		}
  	}
  }
```

Another computer with the same file, copied or through Sync, downloads the bundle from your releases and checks it against that key.

## Bundle size

A bundle contains every file the program refers to, byte for byte. It is compressed, and unpacks once into a store in `~/.cache` that all bundles share, so a library such as GTK or glibc is on the disk once.

| | Bundle | Unpacked |
|---|---|---|
| `jq` | 10.4 MiB | 37.6 MiB |
| `featherpad` (Qt 6) | 143 MiB | 729 MiB |
| `gnome-text-editor` (GTK 4) | 264 MiB | 964 MiB |

On namiOS and NixOS, a part that is also in the system's store, byte for byte, is used from there and not unpacked.

## Compatibility tests

Eight open-source apps were bundled once on Ubuntu 24.04, then started on Ubuntu 20.04 and 24.04, Debian 12, Fedora 45, Arch, openSUSE Tumbleweed, Linux Mint 22.3 and namiOS.

| App | Linux from its makers | Bundle | `--thin` | Ran on |
|---|---|---|---|---|
| Open Surge (game) | Flathub or Snap | 225 MiB | 3.6 MiB | all eight |
| simp (Rust, wgpu) | `cargo install` | 24 MiB | 11.5 MiB | all but Ubuntu 20.04 |
| Strawberry (Qt 6) | a package per release | 358 MiB | 3.7 MiB | all eight |
| Rnote (GTK 4) | Flathub | 263 MiB | 3.6 MiB | all but Ubuntu 20.04 |
| Amberol (GTK 4) | Flathub | 267 MiB | 3.7 MiB | all but Ubuntu 20.04 |
| Element (Electron) | an apt repository | 416 MiB | 3.7 MiB | all eight |
| tmux | a source tarball | 14 MiB | 4.0 MiB | all eight |
| aria2 | source only | 22 MiB | 3.4 MiB | all eight |

With the older software Mesa of Ubuntu 20.04 and Debian 12, Rnote's and Amberol's windows are black on X11; a bundle made with `--mesa` draws. On Linux Mint, all eight opened their windows and drew on X11, which Mint uses; Element did not open a window on Wayland there. `tests/showcase.sh` in nami's repository repeats the tests.

## Limits

- **glibc only.** Bundles do not run on musl distributions such as Alpine.
- **ARM.** ARM bundles made on x86_64 are for command-line programs from the catalog. ARM bundles do not update themselves.
- **First start.** It unpacks the parts not yet in the store, which takes a few seconds for a GTK app. Later starts take about 2 ms.
- **`/tmp` must be writable.** The bundle's files find the shared store through a link there.
- **No sandbox by default.** A bundle is sandboxed only if `sandbox` is set and the computer has bubblewrap. Otherwise it runs with the person's rights, so sign its updates.
- **Licences.** Bundle only software you may distribute.
