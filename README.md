<p align="center"><b>波 nami</b> &nbsp;<i>noun</i> &nbsp;A wave: the water rising, moving on, and coming back.</p>

<p align="center">
  <img src="docs/readme/hero.png" width="100%" alt="nami: the declarative package manager for Linux and macOS. Every app, from any source, in one file. Undo any change. The file lists nixpkgs:ripgrep, flathub:org.gimp.GIMP and cask:rectangle.">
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

**nami is a declarative package manager for Linux and macOS.** You list the apps you want in one plain file, your user.nami.yaml, and nami makes your computer match it. It's YAML, so there's no new language to learn. It works on the distribution you already have (Ubuntu, Fedora, Debian, Mint, Arch and the others), next to apt or dnf, and on a Mac, and you can undo every change.

**Built on Nix:** the packages are [nixpkgs](https://github.com/NixOS/nixpkgs)': over 140,000, in the version you ask for, ready-built and signed. You don't install or learn Nix, and your setup is YAML, not the Nix language ([how nami relates to Nix](#how-does-nami-relate-to-nix)). Flathub apps, AUR packages and tools from PyPI, npm and six other registries go in the same file. On a Mac, so do Homebrew's casks and formulae and App Store apps.

<img src="docs/readme/sources.png" width="100%" alt="Every source, one file. A user.nami.yaml lists nixpkgs:ripgrep, nixpkgs:nodejs: 22, flathub:com.spotify.Client, cask:visual-studio-code, formula:blueutil, appstore:xcode, github:ada/nami-packages/syncthing, aur:google-chrome, pypi:ruff and ./packages/zed. Threads join each line to nami, and nami to its sources: nixpkgs (147,728 packages), Flathub (3,387 apps), Homebrew on a Mac (7,048 Mac apps), the App Store on a Mac, community packages (tested on every change), the AUR on Linux (built for you), language registries on Linux (PyPI, npm, crates.io and more), GitHub releases on Linux (always the newest) and downloads (.deb, .rpm, AppImage).">

<p align="center">
  <img src="docs/readme/try.gif" width="100%" alt="A terminal on Ubuntu 24.04. nami search firefox lists firefox and similar apps instantly. nami install firefox ripgrep downloads them and prints: Installed firefox 161.0.1 and ripgrep 16.0.0, in your user.nami.yaml. cat ~/.config/nami/user.nami.yaml shows the two lines nami wrote.">
</p>

## Install

```sh
curl -fsSL https://namios.dev/install | sh
```

For Linux on x86_64 or ARM, and for Macs with Apple silicon or Intel and macOS 14 (Sonoma) or newer. It takes a minute or two, checks the download against its signed checksums, and you can [read the script first](docs/guide/install.md#read-the-script-first). nami is in alpha: if something isn't working, `nami report` tells us.

<img src="docs/readme/distros.png" width="100%" alt="Tested on Ubuntu, Debian, Fedora, Arch, openSUSE, Alpine and Void, runs on NixOS, and on macOS.">

On a Linux desktop or a Mac it also adds the nami app. Don't want the app? Add `-s -- --no-app` after `sh`. To remove the app later: `sudo nami remove nami-gui` on Linux, or drag nami from Applications to the Trash on a Mac.

On a Mac, Homebrew installs it too: `brew trust --cask shiolabs/tap/nami && brew install shiolabs/tap/nami`. nami updates itself every day.

## Try it

Open a new terminal after installing. Install an app, see what you have, and take it back:

```sh
nami search ripgrep     # find a package (works offline)
nami install ripgrep    # install it; it's added to your user.nami.yaml
nami list               # what you have
nami undo               # take that back
```

What nami does, and the tools it does it instead of:

<img src="docs/readme/replaces.png" width="100%" alt="One tool, instead of many. Install apps: apt, dnf, pacman, Flatpak, Homebrew, or nami install. Pick a version: PPAs, building it yourself, or firefox: 150. Give a project its tools: nvm, pyenv, rbenv, asdf, mise, devbox, direnv, or project.nami.yaml. Run a project's database: Docker Compose, or nami up. Try a tool once: npx, pipx run, nix-shell -p, or nami try. Keep your dotfiles: chezmoi, GNU Stow, yadm, or home/. Keep secrets in git: sops, agenix, or !secret. Set up every computer alike: setup scripts, Ansible, or nami sync. Ship your app to every distro: AppImage, Snap, a package per distro, or nami bundle. All in the same few YAML files, and every change can be undone.">

## Your setup is one file

Write what you want, and `nami apply` makes this computer match: it installs what's listed and removes what isn't. Each apply is a change you can go back to.

<img src="docs/readme/flow.png" width="100%" alt="Your file, ~/.config/nami/user.nami.yaml, lists firefox, nodejs 22 and ripgrep. nami apply installs them on your computer, in /nix, next to apt or dnf. History shows three changes; nami undo goes from the newest back to the one before.">

```yaml
# ~/.config/nami/user.nami.yaml
packages:
  - ripgrep
  - nodejs: 22                 # the newest 22.x
  - git:
      ~/.gitconfig:            # git's settings, kept with git
        user:
          name: Ada
aliases:
  ll: eza -l --git
env:
  EDITOR: hx
```

Add a line, apply, and it's there. Here Ada adds `nodejs: 22` in nano:

<p align="center">
  <img src="docs/readme/apply.gif" width="100%" alt="nano edits ~/.config/nami/user.nami.yaml: under firefox and ripgrep, Ada types - nodejs: 22 and saves. nami apply downloads 10 packages and prints: Applied your user.nami.yaml in 6.8 s, change 2. node --version prints v22.23.5.">
</p>

```sh
nami apply              # make this computer match your user.nami.yaml
nami history            # every change, to go back to
```

## On a Mac

The same file takes Mac apps: Homebrew's casks and formulae, and apps from the Mac App Store.

```yaml
packages:
  - ripgrep                    # nixpkgs
  - cask:visual-studio-code    # Homebrew's cask
  - formula:blueutil           # Homebrew's formula, from its bottle
  - appstore:xcode             # from the App Store
```

App Store apps install once you're signed in to the App Store. nami never asks for your Apple Account's password. A paid app has to be bought first. [Mac apps](https://namios.dev/docs/nami/install#mac-app-store-apps)

## Undo any change

Every install, removal, upgrade and apply is a change you can take back, instantly and with nothing to download. Your file goes back too, so the computer and your user.nami.yaml always agree.

<p align="center">
  <img src="docs/readme/undo.gif" width="100%" alt="nami undo removes nodejs 22.23.5 and prints: Back at change 1, your user.nami.yaml and nami.lock are as they were then; go forward again with nami undo 2. cat ~/.config/nami/user.nami.yaml shows firefox and ripgrep again.">
</p>

```sh
nami undo               # back one change
nami undo 2             # to any change you still have, forward or back
```

## Three files

They take the same keys. Which file you write in decides whose apps and settings they are.

<img src="docs/readme/files.png" width="100%" alt="Three files. ~/.config/nami/user.nami.yaml, for you: packages firefox and ripgrep, an alias ll; nami apply. /etc/nami/system.nami.yaml, for everyone on this computer: packages htop and steam, the service cups.socket; sudo nami apply. project.nami.yaml, for a project: nodejs 22, tasks dev and test; nami shell.">

| File | For | Used by |
|---|---|---|
| `~/.config/nami/user.nami.yaml` | You: your apps, dotfiles, shell and services | `nami install`, `nami apply` (without sudo, or `--user`) |
| `/etc/nami/system.nami.yaml` | Everyone on this computer: apps, services, files in `/etc` | `sudo nami apply` (or `--system`) |
| `project.nami.yaml` | A project's tools, tasks and services, pinned by its `nami.lock` | `nami shell`, `nami run`, `nami up`, inside the project |

[Which file to use](docs/guide/user-nami.md#which-file-to-use) says more.

## Manage your dotfiles

Each settings file stays whole, in its program's own format, in a `home/` folder next to your user.nami.yaml. nami symlinks `home/.gitconfig` to `~/.gitconfig`, and every other file to the same path in your home.

```txt
~/.config/nami/
├── user.nami.yaml                 # packages: [git, helix, zed-editor]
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
nami home adopt                    # what's worth keeping on this computer
nami home adopt ~/.config/helix    # keep files or whole folders
nami import ~/dotfiles             # bring in a dotfiles repo or a Stow folder
```

A program's settings file is kept by itself once it writes one. `nami sync` brings `home/` to your other computers, merged setting by setting, and secrets in it are sealed before git or sync gets them. [Keep a program's settings](docs/guide/program-settings.md) says more.

## Give each project its own tools

A `project.nami.yaml` in a project's folder lists the tools, tasks and services it needs. Everyone who clones it gets the same versions, pinned in `nami.lock`, and none of it is installed for the whole computer.

<p align="center">
  <img src="docs/readme/project.gif" width="100%" alt="In ~/hello, cat project.nami.yaml shows nodejs 22 under packages and a task, test: node test.mjs. nami run test downloads the project's Node.js, writes nami.lock and runs the tests: 2 tests passed. nami shell opens a shell with nodejs 22.23.5, and node --version prints v22.23.5.">
</p>

```yaml
# project.nami.yaml
packages:
  - nodejs: 22
tasks:
  dev: npm run dev
  test: npm test
services:
  - ./services/postgres.nami.yaml   # a database, run by nami: no containers or root
```

```sh
nami shell              # a shell with the project's tools
nami run test           # run a task
nami up                 # start its services
```

[Projects](docs/guide/projects.md) says more.

## Prefer clicking? Use the app

The nami app finds apps, keeps your setup, runs projects and goes back to an earlier change, without a terminal. It edits the same files as the `nami` command. The installer adds it when your computer has a desktop.

<p align="center">
  <img src="docs/readme/app.gif" width="100%" alt="The nami app on Apps, at Get Apps: today's app and popular apps. A search for krita finds Krita; Get installs it. History lists Installed Krita and the change before it, and Undo Last Change takes it back.">
</p>

Get Apps, and the apps you have:

<p>
  <img src="docs/readme/app-apps.png" width="49%" alt="The nami app on Apps, at Get Apps: a search for 147,231 apps and tools, categories, today's app and popular apps.">
  <img src="docs/readme/app-installed.png" width="49%" alt="The nami app on Apps, at Installed: everything up to date, the storage nami uses, and every installed app below, for you or the whole system.">
</p>

## Coming soon: namiOS

<a href="https://namios.dev/namios?ref=github#join"><img src="docs/readme/namios.png" width="100%" alt="namiOS, coming soon: the whole computer from one file. A declarative Linux distribution, built on nami: the desktop, apps and settings, ready from the first start. Join the namiOS Alpha. Beside it, the namiOS desktop: Now Playing, the quick settings, and the Dock."></a>

The same files, one step further: on namiOS, `system.nami.yaml` holds the whole computer, its people, desktop and look as well as its apps. Change a line, or a setting in Settings, and it can be undone like any other change. [See namiOS](https://namios.dev/namios?ref=github), or [join the namiOS alpha](https://namios.dev/namios?ref=github#join) to try it first.

## Ship your app as one file

`nami bundle .` turns your Rust, Go, C/C++, Python, Node, Electron, Zig, Flutter or .NET project into one file that runs on other distributions, old and new, with nothing to install first. It updates itself, taking only updates signed with your key.

<img src="docs/readme/bundle.png" width="100%" alt="Your project, in Rust, Go, C/C++, Python, Node, Electron, Zig, Flutter or .NET; nami bundle . makes one file, myapp-x86_64, 25 MB, glibc and all; --test starts it on Ubuntu 20.04 and 24.04, Debian 12, Fedora, Arch, openSUSE Tumbleweed and Linux Mint. It updates itself, signed. People just run the file: no nami, Nix or root needed.">

```sh
nami bundle .           # one file, with everything it needs
nami bundle . --test    # start it on seven distributions, each in a clean container
```

[Ship your app](docs/guide/ship-your-app.md) says how, and how to publish it.

## Not there yet

nami is alpha: most things work, some won't yet, and things change between releases.

- On a Mac, packages come ready-built only. Desktop `settings:`, Flathub apps, language registries and bundles are Linux's. The nami app isn't notarized yet. [Install on a Mac](docs/guide/install.md#install-on-a-mac) has the list.
- AUR packages build on x86_64 Linux only.
- nami doesn't run on Windows.
- Services in your files need systemd. On Alpine or Void, apps and files work.
- Bundles run on glibc distributions, not musl ones like Alpine. ARM bundles are for command-line programs from the catalog, and don't update themselves yet.

## Docs

- [The guide](docs/guide/README.md): installing, apps, your setup, projects, your own packages and shipping your app. The same pages are at [namios.dev/docs](https://namios.dev/docs/nami/install).
- The reference: [commands](https://namios.dev/docs/reference/commands), [options](https://namios.dev/docs/reference/options) and [examples](https://namios.dev/docs/reference/examples), or `nami --help` and `nami options`.
- [Search packages](https://namios.dev/packages).
- [CHANGELOG.md](CHANGELOG.md): what's in each release.

## Contributing

```sh
./build.sh              # the static binary, target/release/nami, built in a container
cargo test --release    # the unit tests, as yourself
```

Never run a nami you built with `sudo` on your own computer: try it in a container.

- [CONTRIBUTING.md](CONTRIBUTING.md): reporting problems, building, testing and sending a pull request.
- [ARCHITECTURE.md](ARCHITECTURE.md): how nami works inside, and where each part lives.
- [SECURITY.md](SECURITY.md): reporting a vulnerability, and what nami signs.
- [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
- Contact: hi@shiolabs.dev. [Privacy](https://namios.dev/privacy): nami sends no usage data.


## Why nami

- **Any app, in any version.** Over 140,000 packages from nixpkgs, each with its own libraries, so nothing clashes with your distro. Ask for `nodejs: 22` or `python3@3.12` and get the newest of that line.
- **nami doesn't change your distro.** Apps go in `/nix` and nami's own files in `/nami`, not `/usr`, so apt, dnf and your distribution's updates carry on as before.
- **The same setup on every computer.** Put your user.nami.yaml in git, or turn on `nami sync`, and add an app on your laptop to have it on your desktop too.
- **Search is instant, and works offline.** The whole catalog is on your computer.

## How does nami relate to Nix?

nami is its own package manager, written in Rust. It uses nixpkgs' packages and their ready-built, signed downloads from cache.nixos.org, and works next to Nix and on NixOS. What's different:

| | Nix | nami |
|---|---|---|
| Your setup | Written in the Nix language | One plain file, your user.nami.yaml, in YAML |
| Installing it | Nix, then often home-manager and flakes | One program; nothing else to install or learn |
| Finding a package | Evaluates nixpkgs on your computer | A signed catalog, already evaluated: search is instant and works offline |
| Picking a version | Pin a nixpkgs revision, or an overlay | `nodejs: 22`: the newest of that line |
| Dotfiles, settings, services | home-manager, NixOS modules | Your dotfiles in `home/`; `settings:` and `services:` in the same file |
| Going back | Generations of a whole profile | `nami undo`: each change, named, and what it changed |
| Software that isn't packaged | Write a derivation | `nami package from-url` writes a package file from a project's link |

### Performance

<img src="docs/readme/speed.png" width="100%" alt="nami against Nix: search all packages 11 ms against 1.3 s; a new computer with three tools 4.3 s against 8.4 s; start a project's tools again 8 ms against 0.07 s; what you install 33 MB against 114 MB.">

Measured November 19, 2026: nami 0.18.7 and Nix 2.35.6, the same nixpkgs from cache.nixos.org, the middle of three runs, each in a new container. [tests/bench/nami-vs-nix.sh](tests/bench/nami-vs-nix.sh) runs the same comparison on your computer.

Already use Nix? nami works next to it and on NixOS, sharing `/nix/store`, and `nami import` turns a home-manager configuration, a `shell.nix` or a flake into nami files ([Bring your Nix setup](docs/guide/install.md#bring-your-nix-setup)).

## Questions

<details>
<summary><b>Is nami just Nix with a YAML wrapper?</b></summary>

No. nami is its own program, in Rust, and doesn't run Nix to install anything. nixpkgs is evaluated once per release, ahead of time, into a signed catalog, so `nami install ripgrep` is a lookup. nami then downloads the ready-built packages from cache.nixos.org itself and checks the cache's signatures. What it shares with Nix is nixpkgs, cache.nixos.org and `/nix/store`. What it leaves out is the Nix language: anything a file can't say is a package file, and `nami package from-url` writes one from a project's link.
</details>

<details>
<summary><b>Will it get in the way of apt or dnf?</b></summary>

No. Apps go in `/nix/store` and nami's own files in `/nami`, not `/usr`. What nami puts in `/usr` is links: the `nami` command, menu entries and tab completion. Your distribution's packages and updates carry on as before. [Files on disk](https://namios.dev/docs/reference/files-on-disk) lists every path.
</details>

<details>
<summary><b>Is <code>curl | sh</code> safe?</b></summary>

You can [read the script first](docs/guide/install.md#read-the-script-first). It downloads the release, checks it against its `SHA256SUMS` and their signature, and asks for your password once. `nami self-update` only takes a release signed by a key your computer already trusts.
</details>

<details>
<summary><b>Why not Flatpak, or Homebrew on Linux?</b></summary>

nami installs Flathub apps too (`nami install flathub:org.gnome.Calculator`) and keeps them in the same file. It goes further: command-line tools, libraries, any version, dotfiles, settings, services and each project's tools, all in your files, and every change can be undone.
</details>

<details>
<summary><b>What does nami send home?</b></summary>

No usage data and no ID for your computer. Once a day it asks namios.dev for the newest release and catalog (`updates: manual` turns that off), and it downloads packages from cache.nixos.org. `nami search` in a terminal also looks up what you typed in the AUR and the language registries. `nami report` sends only when you run it, after showing you everything it would send. The [privacy page](https://namios.dev/privacy) has the details.
</details>

<details>
<summary><b>How do I remove it?</b></summary>

In the nami app, click **Uninstall nami…** at the bottom of **Installed** (on a Mac, it's in the **nami** menu too). In a terminal, run `sudo nami self-uninstall`, or `curl -fsSL https://namios.dev/uninstall | sh` if the `nami` command doesn't work any more. Either way it removes nami, every app installed with it and its store, and says so before it asks. Your nami files and your home folder stay. [Uninstall nami](docs/guide/install.md#uninstall-nami) has the rest.
</details>

<details>
<summary><b>Is it free?</b></summary>

Yes. nami is MIT-licensed, with nothing to pay for and no account.
</details>



---

<p align="center">
  By <a href="https://shiolabs.dev">Shio Labs</a> · MIT licence (<a href="LICENSE">LICENSE</a>); packages keep their own licences.
</p>
