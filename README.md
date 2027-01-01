<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/readme/logo-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="docs/readme/logo-light.png">
    <img src="docs/readme/logo-any.png" width="64" height="64" alt="nami">
  </picture>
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

**nami is a declarative package manager for Linux and macOS.** `~/.config/nami/user.nami` declares the packages, dotfiles, environment and services of an account:

```hcl
from nixpkgs import {
  ripgrep
  nodejs
}
from aur import google-chrome

user ada {
  packages {
    ripgrep
    nodejs 22
    google-chrome
  }
  aliases {
    ll "ls -l"
  }
  environment {
    EDITOR "nvim"
  }
}
```

`nami apply` resolves the file against the package sources, installs into an isolated store and switches to the new generation atomically. Any generation can be restored. The format is the [nami language](docs/guide/language.md): typed, statically checked, with no evaluation step.

- **Platforms:** Ubuntu, Fedora, Debian, Mint, Arch and other distributions, alongside apt or dnf. macOS 14 and later.
- **Sources:** nixpkgs (150,000 packages, with version constraints), Flathub, the AUR, PyPI, npm, crates.io, Go, RubyGems, NuGet, Hackage, LuaRocks, Swift packages, conda-forge, GitHub, GitLab and Forgejo releases, and local files. On macOS, also Homebrew casks and formulae, and the App Store.
- **Reproducibility:** `nami.lock` pins every package to an exact build.
- **Verification:** downloads are checked against a signature or checksum.

<img src="docs/readme/sources.png" width="100%" alt="Package sources: nixpkgs, the AUR, Flathub, releases of GitHub, GitLab and Forgejo, language registries, Homebrew, the App Store and community packages.">

## Install

```sh
curl -fsSL https://namios.dev/install | sh
```

Linux on x86_64 or ARM. macOS 14 (Sonoma) or later on Apple silicon or Intel. [Windows in WSL 2](docs/guide/install.md#install-on-windows-wsl-2). The [install script](docs/guide/install.md#read-the-script-first) verifies the download against signed checksums. nami is alpha software: `nami report` sends a problem report.

<img src="docs/readme/distros.png" width="100%" alt="Tested on Ubuntu, Debian, Fedora, Arch, openSUSE, Alpine and Void. Runs on NixOS and macOS.">

On a Linux desktop or a Mac, the script also installs the nami app. `sh -s -- --no-app` omits it. To remove the app: `nami remove --system nami-gui` on Linux, or move nami from Applications to the Trash on a Mac.

With Homebrew: `brew trust --cask shiolabs/tap/nami && brew install shiolabs/tap/nami`. nami checks for updates to itself daily.

## Basic commands

Open a new terminal after installing.

| Command | Description |
|---|---|
| `nami search ripgrep` | Search the catalog, offline |
| `nami install ripgrep` | Install it and add it to user.nami |
| `nami list` | List installed packages |
| `nami undo` | Roll back the last change |

<p align="center">
  <img src="docs/readme/readme.gif" width="100%" alt="nami install jq downloads 3 packages, 1.3 MB, and installs jq 1.8.2. cat ~/.config/nami/user.nami shows jq imported from nixpkgs and listed in packages. nami undo removes it and restores user.nami and nami.lock.">
</p>

Tools it replaces:

| Task | Replaces | nami |
|---|---|---|
| Package management | apt, dnf, pacman, Flatpak, Homebrew | `nami install` |
| Version pinning | PPAs, source builds | `firefox 150` |
| Toolchains | nvm, pyenv, rbenv, asdf, mise, devbox, direnv | `project.nami` |
| Development services | Docker Compose | `nami up` |
| Ephemeral tools | npx, pipx run, nix-shell -p | `nami try` |
| Dotfiles | chezmoi, GNU Stow, yadm | `home/` |
| Secrets | sops, agenix | `secret` |
| Computer setup | Setup scripts | `nami apply` |
| Distribution | AppImage, Snap, a package per distribution | `nami bundle` |
| Container images | Dockerfile, docker build | `nami image` |
| Several servers | Ansible | `nami deploy` (experimental) |

## Declarative configuration

`nami apply` installs what `user.nami` lists and removes what it does not list. Each apply creates a generation.

In `user.nami`, an import binds each package name to its source, and `packages` lists what to install. `nami install` writes both.

| Command | Description |
|---|---|
| `nami apply` | Make the computer match user.nami |
| `nami history` | List generations |

## macOS

Three more sources: Homebrew casks, Homebrew formulae and the Mac App Store.

```hcl
from nixpkgs import ripgrep
from cask import visual-studio-code
from formula import blueutil
from appstore import xcode

user ada {
  packages {
    ripgrep
    visual-studio-code
    blueutil
    xcode
  }
}
```

App Store apps require a signed-in App Store account. nami never asks for the Apple Account password. Paid apps must be bought first. See [Mac apps](https://namios.dev/docs/nami/install#mac-app-store-apps).

## Atomic rollback

Every install, removal, upgrade and apply creates a generation. A rollback switches a symlink, downloads nothing, and restores `user.nami` and `nami.lock` with it.

| Command | Description |
|---|---|
| `nami undo` | Restore the previous generation |
| `nami undo 2` | Restore generation 2, older or newer |

## Files and scope

The file sets the scope. All three use the same language.

| File | Scope |
|---|---|
| `~/.config/nami/user.nami` | One account: packages, dotfiles, shell, services |
| `/etc/nami/system.nami` | The computer: packages, services, `/etc` |
| `project.nami` | A directory: tools, tasks, services |

`nami apply` applies `user.nami`, `nami apply --system` applies `system.nami`. `nami shell`, `nami run` and `nami up` read `project.nami`.

See [Scopes](docs/guide/user-nami.md#scopes).

## Dotfile management

Files in `home/`, next to `user.nami`, are symlinked to the same path in the home directory: `home/.gitconfig` to `~/.gitconfig`. They keep their program's format.

```txt
~/.config/nami/
├── user.nami
└── home/
    ├── .gitconfig
    └── .config/
        ├── helix/config.toml
        └── zed/settings.json
```

| Command | Description |
|---|---|
| `nami home adopt` | List candidates on this computer |
| `nami home adopt ~/.config/helix` | Add files or directories |
| `nami import ~/dotfiles` | Import a dotfiles repository or a Stow directory |

When a program writes a new settings file, nami adds it to `home/`. `nami sync` replicates `home/` to other computers and merges it per setting. Secrets are sealed before they reach git or sync. See [Dotfiles and program settings](docs/guide/program-settings.md).

## Project environments

`project.nami` declares a directory's tools, tasks and services. `nami.lock` pins the versions. Nothing is installed outside the project. Services run without containers or root.

`project.nami`:

```hcl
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
    postgres
  }
}
```

| Command | Description |
|---|---|
| `nami shell` | A shell with the project's tools |
| `nami run test` | Run a task |
| `nami up` | Start its services |

See [Projects](docs/guide/projects.md).

## Graphical client

The nami app installs packages, edits the configuration, runs projects and rolls back changes. It edits the same files as the `nami` command. The installer adds it on computers with a desktop.

<p align="center">
  <img src="docs/readme/app.gif" width="100%" alt="The nami app on Apps, at Get Apps: today's app and popular apps. A search for krita finds Krita; Get installs it. History lists Installed Krita and the change before it, and Undo Last Change takes it back.">
</p>

## namiOS

An immutable, declarative Linux distribution built on nami. `system.nami` declares the whole system: users, desktop, settings and packages. Settings edits the same file. namiOS is alpha software. [Download](https://namios.dev/welcome) · [Documentation](https://namios.dev/docs/namios/system-nami) · [Source](https://github.com/shiolabs/namios)

## Single-file executables

`nami bundle .` builds a Rust, Go, C/C++, Python, Node, Electron, Zig, Flutter or .NET project into one executable that includes its dependencies, down to glibc. Bundles install signed updates, verified against the publisher's key.

| Command | Description |
|---|---|
| `nami bundle .` | Build the bundle |
| `nami bundle . --test` | Run it on seven distributions, in clean containers |

See [Ship your app](docs/guide/ship-your-app.md).

## Limitations

nami is alpha software. Behaviour can change between releases.

- macOS: your own packages, `extends`, unfree apps, tools from language registries and nixpkgs packages without a Mac build are built locally. Desktop `settings`, Flathub and bundles are Linux only. The nami app is not notarized. See [Install on a Mac](docs/guide/install.md#install-on-a-mac).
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

| Command | Description |
|---|---|
| `./build.sh` | The static binary, target/release/nami, built in a container |
| `cargo test --release` | The unit tests, without root |

Do not run a locally built nami with `sudo` on your own computer. Use a container.

- [CONTRIBUTING.md](CONTRIBUTING.md): reporting problems, building, testing and sending a pull request.
- [ARCHITECTURE.md](ARCHITECTURE.md): internal design and code layout.
- [SECURITY.md](SECURITY.md): vulnerability reports and signing.
- [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
- Contact: hi@shiolabs.dev. [Privacy](https://namios.dev/privacy): nami sends no usage data.

## Properties

- **Isolation:** packages are stored in `/nix`, nami's own files in `/nami`. Files owned by apt, dnf or the distribution are not modified.
- **Version constraints:** `nodejs 22` or `python3@3.12` selects the newest matching release.
- **Flakes:** `from github.com/owner/repo import name` installs a package that the repository defines in its `flake.nix`. nami evaluates the flake itself; Nix is not required ([Packages from a flake](docs/guide/packages.md#packages-from-a-flake)).
- **Replication:** `user.nami` in git, or `nami sync`, applies one configuration to several computers.
- **Offline search:** the catalog is stored locally.

## How does nami relate to Nix?

nami is its own package manager, written in Rust. nixpkgs is one of its sources: nami installs its prebuilt, signed packages from cache.nixos.org and does not depend on Nix or the Nix language. It works next to Nix and on NixOS. `nami import` converts a home-manager configuration, a `shell.nix` or a flake to nami files ([Import a Nix setup](docs/guide/install.md#bring-your-nix-setup)).

| nixpkgs feature | In nami |
|---|---|
| Prebuilt packages | Downloaded from cache.nixos.org |
| Unfree packages, which the cache does not have | Built locally from nixpkgs' build definition |
| `overrideAttrs`: patches, flags, source, dependencies | [`extends`](docs/guide/packages.md#change-a-nixpkgs-package) in a `package.nami`. On x86_64 Linux and macOS, nami rebuilds that package and downloads its dependencies |
| `override`: a package's function arguments, such as `withGTK3 = false` | Not supported: this requires evaluating the Nix expression |
| Overlays that rebuild every dependent package | Not supported. [`replace`](docs/guide/packages.md#replace-a-library-everywhere) substitutes one library without rebuilding its dependents |
| Building the whole dependency graph from source | Not supported |

## Questions

<details>
<summary><b>Is nami a wrapper around Nix?</b></summary>

No. nami does not run Nix to install packages. nixpkgs is evaluated once per release, ahead of time, into a signed catalog, so `nami install ripgrep` is a lookup. nami downloads the packages from cache.nixos.org and verifies the cache's signatures. It shares nixpkgs, cache.nixos.org and `/nix/store` with Nix. The nami language has no functions or loops. Its one condition, [`on`](docs/guide/language.md#conditions), tests the system, the processor or the computer's name.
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
- In a terminal: as root, `nami self-uninstall`, or `curl -fsSL https://namios.dev/uninstall | sh` if the `nami` command does not work.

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
