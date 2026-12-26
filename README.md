<p align="center">
  <img src="docs/readme/hero.png" width="100%" alt="nami: the declarative package manager for Linux and macOS. Packages, dotfiles, environment, services. One file, atomic rollback. The file imports ripgrep from nixpkgs, prettier from npm and rectangle from cask, and lists them in packages.">
</p>

<p align="center">
  <a href="https://github.com/shiolabs/nami/actions/workflows/ci.yml"><img src="https://raster.shields.io/github/actions/workflow/status/shiolabs/nami/ci.yml?branch=main&label=CI" alt="CI"></a>
  <a href="LICENSE"><img src="https://raster.shields.io/badge/license-MIT-45577a" alt="MIT licence"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="docs/guide/README.md">Docs</a> ·
  <a href="https://namios.dev/packages">Search packages</a> ·
  <a href="CHANGELOG.md">What's new</a>
</p>

**nami is a declarative package manager for Linux and macOS.** Packages, dotfiles, environment and services are declared in `user.nami`, written in the [nami language](docs/guide/language.md). `nami apply` resolves the file against the package sources, installs into an isolated store and switches to the new generation atomically. Any generation can be restored.

- **Platforms:** Ubuntu, Fedora, Debian, Mint, Arch and other distributions, alongside apt or dnf. macOS 14 and later.
- **Sources:** nixpkgs (150,000 packages, with version constraints), Flathub, the AUR, PyPI, npm, crates.io, Go, RubyGems, NuGet, Hackage, LuaRocks, GitHub releases and local files. On macOS, also Homebrew casks and formulae, and the App Store.
- **Reproducibility:** `nami.lock` pins every package to an exact build.
- **Verification:** downloads are checked against a signature or checksum.

<img src="docs/readme/sources.png" width="100%" alt="Package sources. A user.nami imports ripgrep from nixpkgs, Spotify from flathub, visual-studio-code from cask, blueutil from formula, xcode from appstore, syncthing from github.com/ada/nami-packages, google-chrome from aur, ruff from pypi and zed from ./packages. Threads join each line to nami, and nami to its sources: nixpkgs (154,875 packages), Flathub (3,425 apps), Homebrew on a Mac (7,111 Mac apps), the App Store on a Mac, community packages (tested in CI), the AUR on Linux (built locally), language registries (PyPI, npm, crates.io and more), GitHub releases on Linux (latest release) and downloads (.deb, .rpm, AppImage).">

<p align="center">
  <img src="docs/readme/try.gif" width="100%" alt="A terminal on Ubuntu 24.04. nami search firefox lists firefox and similar apps instantly. nami install firefox ripgrep downloads them and prints: Installed firefox 161.0.1 and ripgrep 16.0.0, in your user.nami. cat ~/.config/nami/user.nami shows the two lines nami wrote.">
</p>

## Install

```sh
curl -fsSL https://namios.dev/install | sh
```

Linux on x86_64 or ARM. macOS 14 (Sonoma) or later on Apple silicon or Intel. The [install script](docs/guide/install.md#read-the-script-first) verifies the download against signed checksums. nami is alpha software: `nami report` sends a problem report.

<img src="docs/readme/distros.png" width="100%" alt="Tested on Ubuntu, Debian, Fedora, Arch, openSUSE, Alpine and Void, runs on NixOS, and on macOS.">

On a Linux desktop or a Mac, the script also installs the nami app. `sh -s -- --no-app` omits it. To remove the app: `sudo nami remove nami-gui` on Linux, or move nami from Applications to the Trash on a Mac.

With Homebrew: `brew trust --cask shiolabs/tap/nami && brew install shiolabs/tap/nami`. nami checks for updates to itself daily.

## Basic commands

Open a new terminal after installing.

```sh
nami search ripgrep     # search the catalog, offline
nami install ripgrep    # install it and add it to user.nami
nami list               # list installed packages
nami undo               # roll back the last change
```

Tools it replaces:

<img src="docs/readme/replaces.png" width="100%" alt="Tools nami replaces. Package management: apt, dnf, pacman, Flatpak, Homebrew; nami install. Version pinning: PPAs, source builds; firefox 150. Toolchains: nvm, pyenv, rbenv, asdf, mise, devbox, direnv; project.nami. Development services: Docker Compose; nami up. Ephemeral tools: npx, pipx run, nix-shell -p; nami try. Dotfiles: chezmoi, GNU Stow, yadm; home/. Secrets: sops, agenix; secret. Provisioning: setup scripts, Ansible; nami sync. Distribution: AppImage, Snap, a package per distro; nami bundle.">

## Declarative configuration

`nami apply` installs what `user.nami` lists and removes what it does not list. Each apply creates a generation.

<img src="docs/readme/flow.png" width="100%" alt="Configuration: ~/.config/nami/user.nami lists firefox, nodejs 22 and ripgrep. nami apply installs them in /nix, separate from apt and dnf. Generations 1 to 3; nami undo rolls back from 3 to 2.">

```hcl
// ~/.config/nami/user.nami
from nixpkgs import {
    ripgrep
    nodejs
    git
}
from aur import google-chrome

user ada {
    packages {
        google-chrome
        ripgrep
        nodejs 22  // the newest 22.x
        git {
            ~/.gitconfig {  // git's settings, kept with git
                user {
                    name "Ada"
                }
            }
        }
    }
    aliases {
        ll "eza -l --git"
    }
    environment {
        EDITOR "hx"
    }
}
```

An import binds each package name to its source. `packages` lists what to install. `nami install` writes both. Adding `nodejs 22` in an editor:

<p align="center">
  <img src="docs/readme/apply.gif" width="100%" alt="nano edits ~/.config/nami/user.nami: under firefox and ripgrep, Ada types - nodejs: 22 and saves. nami apply downloads 10 packages and prints: Applied your user.nami in 6.8 s, change 2. node --version prints v22.23.5.">
</p>

```sh
nami apply              # make the computer match user.nami
nami history            # list generations
```

## macOS

Three more sources: Homebrew casks, Homebrew formulae and the Mac App Store.

```hcl
from nixpkgs import ripgrep
from cask import visual-studio-code
from formula import blueutil
from appstore import xcode

user ada {
    packages {
        ripgrep  // nixpkgs
        visual-studio-code  // Homebrew's cask
        blueutil  // Homebrew's formula, from its bottle
        xcode  // from the App Store
    }
}
```

App Store apps require a signed-in App Store account. nami never asks for the Apple Account password. Paid apps must be bought first. See [Mac apps](https://namios.dev/docs/nami/install#mac-app-store-apps).

## Atomic rollback

Every install, removal, upgrade and apply creates a generation. A rollback switches a symlink, downloads nothing, and restores `user.nami` and `nami.lock` with it.

<p align="center">
  <img src="docs/readme/undo.gif" width="100%" alt="nami undo removes nodejs 22.23.5 and prints: Back at change 1, your user.nami and nami.lock are back to that change; go forward again with nami undo 2. cat ~/.config/nami/user.nami shows firefox and ripgrep again.">
</p>

```sh
nami undo               # the previous generation
nami undo 2             # any kept generation, older or newer
```

## Files and scope

The file sets the scope. All three use the same language.

<img src="docs/readme/files.png" width="100%" alt="File scopes. User: ~/.config/nami/user.nami, with firefox, ripgrep and an alias; nami apply. System: /etc/nami/system.nami, with htop from nixpkgs, google-chrome from the AUR and the service cups.socket; sudo nami apply. Project: project.nami, with nodejs 22 and the tasks dev and test; nami shell.">

| File | Scope | Commands |
|---|---|---|
| `~/.config/nami/user.nami` | One account: packages, dotfiles, shell, services | `nami install`, `nami apply` (without sudo, or `--user`) |
| `/etc/nami/system.nami` | The computer: packages, services, files in `/etc` | `sudo nami apply` (or `--system`) |
| `project.nami` | A directory: tools, tasks and services, pinned in `nami.lock` | `nami shell`, `nami run`, `nami up`, inside the project |

See [Scopes](docs/guide/user-nami.md#scopes).

## Dotfile management

Files in `home/`, next to `user.nami`, are symlinked to the same path in the home directory: `home/.gitconfig` to `~/.gitconfig`. They keep their program's format.

```txt
~/.config/nami/
├── user.nami                      # git, helix and zed-editor in packages
└── home/
    ├── .gitconfig                 # linked at ~/.gitconfig
    └── .config/
        ├── helix/config.toml      # linked at ~/.config/helix/config.toml
        └── zed/settings.json      # linked at ~/.config/zed/settings.json
```

<p align="center">
  <img src="docs/readme/dotfiles.gif" width="100%" alt="nami home adopt lists what's worth keeping: Helix's settings, ~/.bashrc, ~/.profile and ~/.gitconfig. nami home adopt ~/.gitconfig ~/.config/helix keeps both in ~/.config/nami/home, moves the originals to .nami-backup and prints: 2 files in your setup now, linked from ~/.config/nami/home. find lists the two files in home/, and readlink -f ~/.gitconfig prints /home/ada/.config/nami/home/.gitconfig.">
</p>

```sh
nami home adopt                    # list candidates on this computer
nami home adopt ~/.config/helix    # add files or directories
nami import ~/dotfiles             # import a dotfiles repository or a Stow directory
```

When a program writes a new settings file, nami adds it to `home/`. `nami sync` replicates `home/` to other computers and merges it per setting. Secrets are sealed before they reach git or sync. See [Dotfiles and program settings](docs/guide/program-settings.md).

## Project environments

`project.nami` declares a directory's tools, tasks and services. `nami.lock` pins the versions. Nothing is installed outside the project.

<p align="center">
  <img src="docs/readme/project.gif" width="100%" alt="In ~/hello, cat project.nami shows nodejs 22 under packages and a task, test: node test.mjs. nami run test downloads the project's Node.js, writes nami.lock and runs the tests: 2 tests passed. nami shell opens a shell with nodejs 22.23.5, and node --version prints v22.23.5.">
</p>

```hcl
// project.nami
from nixpkgs import nodejs
from ./services import postgres

project hello {
    packages {
        nodejs 22
    }
    tasks {
        dev "npm run dev"
        test "npm test"
    }
    services {
        postgres  // runs without containers or root
    }
}
```

```sh
nami shell              # a shell with the project's tools
nami run test           # run a task
nami up                 # start its services
```

See [Projects](docs/guide/projects.md).

## Graphical client

The nami app installs packages, edits the configuration, runs projects and rolls back changes. It edits the same files as the `nami` command. The installer adds it on computers with a desktop.

<p align="center">
  <img src="docs/readme/app.gif" width="100%" alt="The nami app on Apps, at Get Apps: today's app and popular apps. A search for krita finds Krita; Get installs it. History lists Installed Krita and the change before it, and Undo Last Change takes it back.">
</p>

Package search and installed packages:

<p>
  <img src="docs/readme/app-apps.png" width="49%" alt="The nami app on Apps, at Get Apps: a search for 147,231 apps and tools, categories, today's app and popular apps.">
  <img src="docs/readme/app-installed.png" width="49%" alt="The nami app on Apps, at Installed: everything up to date, the storage nami uses, and every installed app below, for you or the whole system.">
</p>

## Coming soon: namiOS

<a href="https://namios.dev/namios?ref=github#join"><img src="docs/readme/namios.png" width="100%" alt="namiOS, coming soon: immutable, declarative, agent-first Linux. A Linux distribution built on nami. System, desktop and users are declared in one file. Join the namiOS Alpha."></a>

An immutable, declarative Linux distribution built on nami. `system.nami` declares the whole system: users, desktop, settings and packages. Settings edits the same file. [namiOS](https://namios.dev/namios?ref=github) · [Join the alpha](https://namios.dev/namios?ref=github#join)

## Single-file executables

`nami bundle .` builds a Rust, Go, C/C++, Python, Node, Electron, Zig, Flutter or .NET project into one executable that includes its dependencies, down to glibc. Bundles install signed updates, verified against the publisher's key.

<img src="docs/readme/bundle.png" width="100%" alt="Source in Rust, Go, C/C++, Python, Node, Electron, Zig, Flutter or .NET; nami bundle . builds one executable, myapp-x86_64, 25 MB, with all dependencies down to glibc; --test runs it on Ubuntu 20.04 and 24.04, Debian 12, Fedora, Arch, openSUSE Tumbleweed and Linux Mint. Signed updates. Runs without nami, Nix or root.">

```sh
nami bundle .           # build the bundle
nami bundle . --test    # run it on seven distributions, in clean containers
```

See [Ship your app](docs/guide/ship-your-app.md).

## Limitations

nami is alpha software. Behaviour can change between releases.

- macOS: unfree apps and tools from language registries are built locally. Desktop `settings`, Flathub and bundles are Linux only. The nami app is not notarized. See [Install on a Mac](docs/guide/install.md#install-on-a-mac).
- AUR packages build on x86_64 Linux only.
- Windows is not supported.
- `services` requires systemd. On Alpine and Void, packages and files work.
- Bundles require glibc and do not run on musl distributions such as Alpine. ARM bundles built on x86_64 support command-line programs from the catalog. ARM bundles have no updates.

## Docs

- [Guide](docs/guide/README.md): installation, configuration, projects, packages and bundles. Also at [namios.dev/docs](https://namios.dev/docs/nami/install).
- Reference: [language](docs/guide/language.md), [commands](https://namios.dev/docs/reference/commands), [options](https://namios.dev/docs/reference/options) and [examples](https://namios.dev/docs/reference/examples), or `nami --help` and `nami options`.
- [Search packages](https://namios.dev/packages).
- [CHANGELOG.md](CHANGELOG.md)

## Ideas and requests

- **Ideas:** post and vote in [Ideas](https://github.com/shiolabs/nami/discussions/categories/ideas). Ideas with the most votes become requests.
- **Requests:** [open one](https://github.com/shiolabs/nami/issues/new/choose), or vote on an existing one with 👍. Votes set the priority.
- **[Roadmap](https://github.com/orgs/shiolabs/projects/1):** the status of every request for nami and namiOS.

## Contributing

```sh
./build.sh              # the static binary, target/release/nami, built in a container
cargo test --release    # the unit tests, without root
```

Do not run a locally built nami with `sudo` on your own computer. Use a container.

- [CONTRIBUTING.md](CONTRIBUTING.md): reporting problems, building, testing and sending a pull request.
- [ARCHITECTURE.md](ARCHITECTURE.md): internal design and code layout.
- [SECURITY.md](SECURITY.md): vulnerability reports and signing.
- [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
- Contact: hi@shiolabs.dev. [Privacy](https://namios.dev/privacy): nami sends no usage data.


## Properties

- **Isolation:** packages are stored in `/nix`, nami's own files in `/nami`. Files owned by apt, dnf or the distribution are not modified.
- **Version constraints:** `nodejs 22` or `python3@3.12` selects the newest matching release.
- **Replication:** `user.nami` in git, or `nami sync`, applies one configuration to several computers.
- **Offline search:** the catalog is stored locally.

## How does nami relate to Nix?

nami is its own package manager, written in Rust. nixpkgs is one of its sources: nami installs its prebuilt, signed packages from cache.nixos.org and does not depend on Nix or the Nix language. It works next to Nix and on NixOS. `nami import` converts a home-manager configuration, a `shell.nix` or a flake to nami files ([Import a Nix setup](docs/guide/install.md#bring-your-nix-setup)).

## Questions

<details>
<summary><b>Is nami a wrapper around Nix?</b></summary>

No. nami does not run Nix to install packages. nixpkgs is evaluated once per release, ahead of time, into a signed catalog, so `nami install ripgrep` is a lookup. nami downloads the packages from cache.nixos.org and verifies the cache's signatures. It shares nixpkgs, cache.nixos.org and `/nix/store` with Nix. The nami language has no functions, loops or conditions.
</details>

<details>
<summary><b>Does it conflict with apt or dnf?</b></summary>

No. Packages are stored in `/nix/store` and nami's own files in `/nami`. In `/usr`, nami creates only links: the `nami` command, menu entries and shell completions. [Files on disk](https://namios.dev/docs/reference/files-on-disk) lists every path.
</details>

<details>
<summary><b>How is the install script verified?</b></summary>

The script downloads the release, verifies it against its signed `SHA256SUMS`, and asks for the password once. It can be [read first](docs/guide/install.md#read-the-script-first). `nami self-update` accepts only releases signed by a key the computer already trusts.
</details>

<details>
<summary><b>How does it differ from Flatpak and Homebrew on Linux?</b></summary>

nami also manages version constraints, dotfiles, settings, services and project environments, in one file with rollback. Flathub is one of its sources: `nami install flathub:org.gnome.Calculator`.
</details>

<details>
<summary><b>What data does nami send?</b></summary>

No usage data and no computer ID. Network requests:

- Once a day, a check at namios.dev for the newest release and catalog. `updates manual` in system.nami disables it.
- Package downloads, from cache.nixos.org and the other sources you use.
- `nami search` in a terminal queries the AUR and the language registries with the search term.
- `nami report` runs only on request and shows the report before sending it.

See the [privacy page](https://namios.dev/privacy).
</details>

<details>
<summary><b>How is nami removed?</b></summary>

- In the nami app: **Uninstall nami…** at the bottom of **Installed** (on a Mac, also in the **nami** menu).
- In a terminal: `sudo nami self-uninstall`, or `curl -fsSL https://namios.dev/uninstall | sh` if the `nami` command does not work.

This removes nami, every package installed with it and the store, after a confirmation. Your nami files and home directory are kept. See [Uninstall nami](docs/guide/install.md#uninstall-nami).
</details>

<details>
<summary><b>What does it cost?</b></summary>

Nothing. nami is MIT-licensed and requires no account.
</details>



---

<p align="center">
  By <a href="https://shiolabs.dev">Shio Labs</a> · MIT licence (<a href="LICENSE">LICENSE</a>); packages keep their own licences.
</p>
