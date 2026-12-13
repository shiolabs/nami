---
title: "Keep a program's settings"
description: "Keep your dotfiles as the files they are, in a home/ folder next to your nami file that mirrors your home: linked automatically, merged setting by setting, synced, with their secrets sealed."
---

## Manage your dotfiles

Your settings files stay whole, in each program's own format. Keep them in a `home/` folder next to your nami file. When you apply, nami symlinks each one to the same path in your home:

```txt
~/.config/nami/
├── user.nami.yaml
└── home/
    ├── .gitconfig                     # linked at ~/.gitconfig
    ├── .zshrc                         # linked at ~/.zshrc
    └── .config/
        ├── fish/config.fish           # linked at ~/.config/fish/config.fish
        └── zed/settings.json          # linked at ~/.config/zed/settings.json
```

Your nami file doesn't list them. Put a file in `home/`, and the next apply links it. Take one out, and the next apply takes its link away. Edit a file in the program or in `home/`: it's one file, ready to commit.

## Keep files you already have

`nami home adopt` copies files, or whole folders, into `home/` and links them back:

```sh
nami home adopt ~/.gitconfig ~/.config/fish ~/.config/zed
```

```text
keeping ~/.gitconfig in ~/.config/nami/home/.gitconfig
keeping ~/.config/fish/config.fish in ~/.config/nami/home/.config/fish/config.fish
keeping ~/.config/fish/functions/ll.fish in ~/.config/nami/home/.config/fish/functions/ll.fish
keeping ~/.config/zed/settings.json in ~/.config/nami/home/.config/zed/settings.json (zed-editor's)
left out ~/.config/fish/fish_history: an app's state (cache, history, logs)
✓ 4 files in your setup now, linked from ~/.config/nami/home
```

A folder brings its settings files. Caches, history, logs, sockets, large files and files that aren't text are left out, and said.

- `--dry-run` lists what would be kept, and changes nothing.
- `nami undo` takes it back: the links go, and your own files are back where they were.
- Your own file is kept as `<file>.nami-backup` until then.

## Find what's worth keeping

`nami home adopt` on its own lists the files on this computer worth keeping: the settings files of programs you have, dotfiles like `~/.gitconfig` and `~/.zshrc`, and the files in `~/.config/<program>/` of programs that are installed.

```sh
nami home adopt
```

```text
Worth keeping in your setup:
  ~/.config/helix/config.toml  helix's settings
  ~/.gitconfig  a dotfile
  ~/.zshrc  a dotfile · has a secret (GITHUB_TOKEN, line 12): git only gets it sealed
  ~/.config/starship.toml  a dotfile

Keep one: nami home adopt <file> · Keep them all: nami home adopt --all
```

`nami home adopt --all` keeps every one, once you say yes. In the [nami app](nami-app.md), **Your Setup** lists the same files under **Found in your home**, each with **Keep**, and **Keep All**.

## Settings a program writes, kept by themselves

When you install a program nami knows, its settings file is kept as soon as the program writes one. The next apply, or the daily update, moves the file into `home/` and links it back, and says so:

```text
kept zed-editor's ~/.config/zed/settings.json in ~/.config/nami/home/.config/zed/settings.json: it's linked from there now
```

A program's settings file is linked while the program is installed, from your setup, the computer's, or anywhere on this computer. `nami home list` shows each file, and the ones waiting for their program.

To keep them yourself instead, turn it off in your nami file:

```yaml file="~/.config/nami/user.nami.yaml"
keep-settings: false
```

## Apps that save their own settings

Zed, Claude Code and many other apps save to their settings file themselves. Through the link, what they save lands in your `home/` file.

Some apps save by writing a new file in place of the link. `nami apply`, `nami status` and the daily update take that file's changes into your `home/` file and link it again. When you changed the `home/` file too, the two are merged setting by setting, and your `home/` file wins where both changed the same setting. The app's version is then kept as `<file>.nami-backup`.

nami merges JSON (with comments), TOML, YAML, INI, gitconfig, `.env` and KDL files setting by setting. Any other file, like a `.vimrc` or an `init.lua`, is taken whole.

### KDL files

niri's and zellij's `config.kdl` are KDL files. In one, each node is a setting. A node's arguments and properties are its value. The nodes inside its `{ }` are settings of their own.

nami matches the nodes of the two versions this way:

- By name: `layout`, `gaps`, niri's bind `Mod+T`, zellij's mode `normal`.
- By name and first argument, where a name repeats: `spawn-at-startup "waybar"`, `output "eDP-1"`, zellij's `bind "Ctrl g"`.
- Whole, where a name repeats with the same first argument or with none, like niri's `window-rule` blocks. Nothing inside such a node is merged. When both versions changed the same one, the file gets both.

The merged file is your `home/` file with the app's changes written into it. Its comments and layout stay. A node taken from the app's version brings that version's comments.

```sh
nami home diff
```

```text
~/.config/zed/settings.json
  the app saved it as a file of its own: nami apply takes it into ~/.config/nami/home/.config/zed/settings.json and links it again
  ~ vim_mode: false -> true
```

`nami home keep` takes it in at once. `nami home undo <file>` links it again and keeps the app's version aside.

## Secrets in your settings files

Settings files hold tokens and passwords: `~/.config/gh/hosts.yml`, `~/.npmrc`, an `export GITHUB_TOKEN=...` in `~/.zshrc`. The file in your home keeps them, so your programs work. Git never gets them in plain text.

Before a `home/` file goes into git, nami seals each secret in it for the people in your repo's `.nami-recipients`, as it seals `!secret` values, and writes it as `nami-sealed:...`. Where the file comes out again, on your other computers, it's opened.

```yaml file="what git has of home/.config/gh/hosts.yml"
github.com:
    oauth_token: nami-sealed:YWdlLWVuY3J5cHRpb24ub3JnL3YxCi0+IFgyNTUxOSBq...
    user: ada
```

nami finds a secret three ways:

- a setting whose name says so: `password`, `token`, `api_key`, `client_secret` and the like
- a value in a known token's shape (`ghp_...`, `sk-...`, `xoxb-...`, `AKIA...`, `npm_...`), a private key, or a password in an address (`https://ada:...@host`)
- a long value that looks random

In a config repo, nami sets up the repo's git to seal them as it takes a file in, and to check each commit. `nami sync` seals them before it sends anything. A file that isn't text and looks like it holds a secret isn't sent. When nami keeps a file with a secret in it, it says where the secret is.

A computer that can't open a secret keeps its own file unchanged. To let another computer open them, see [Secrets](secrets.md).

## Files of a config repo

In a [config repo](config-repos.md), `shared/home/` is every computer's, and `<computer>/<login>/home/` is this computer's alone. When both have a file, this computer's is linked.

```txt
nami-config/
├── shared/
│   ├── user.nami.yaml
│   └── home/
│       └── .gitconfig              # on every computer
└── laptop/
    └── ada/
        ├── user.nami.yaml          # lists ../../shared/user.nami.yaml
        └── home/
            └── .config/kitty/kitty.conf   # on the laptop only
```

`nami home adopt` puts a file in `shared/home/`. With `--this-computer`, it goes in this computer's `home/`.

The computer's files work the same way. An `etc/` folder next to `system.nami.yaml` mirrors `/etc`: `etc/ssh/sshd_config.d/10-mine.conf` is `/etc/ssh/sshd_config.d/10-mine.conf`. `sudo nami apply` writes them, as it writes the file's other `/etc` files.

## Bring in a dotfiles repo

`nami import` takes an existing dotfiles repo, or a GNU Stow folder, into `home/`:

```sh
nami import ~/dotfiles --dry-run
nami import ~/dotfiles
```

- A Stow folder has a folder per program, each laid out as a home: `zsh/.zshrc`, `nvim/.config/nvim/init.lua`.
- A repo laid out as a home has `.zshrc` and `.config/` at its top.
- A repo without the dots is read as rcm reads it: `zshrc` is `~/.zshrc`, `config/nvim` is `~/.config/nvim`.

README, LICENSE, install scripts and git's own files stay out. Stow's links into the repo are taken away, and nami's links take their place.

## From Home Manager

`nami import` writes the settings of a Home Manager module as the program's own file, in `home/`, and lists the program:

```yaml file="~/.config/nami/user.nami.yaml" diff
  packages:
+   - go
+   - zed-editor
```

```txt
home/.config/go/env
home/.config/zed/settings.json
```

It does this for Zed's settings and keymap, Helix's config and languages, Go's env and telemetry, Git's config and ignores, Claude Code's settings, memory, rules, agents and commands, and AeroSpace's settings. `--dry-run` lists the files it would write. nami doesn't change a file that's already in `home/`.

## A file of another name, or in two places

`source:` links a file of your repo to a place in your home, for a file whose name differs from its place, or one file in two places:

```yaml file="~/.config/nami/user.nami.yaml"
packages:
  - neovim:
      ~/.config/nvim/init.lua:
        source: ./home/.config/nvim/init.lua
      ~/.vim/vimrc:
        source: ./shared/vimrc
```

A `source:` line wins over `home/` for its path.

## From files/ and source: lines

nami 0.26.3 kept a program's file in `files/` and linked it with a `source:` line. Those keep working. `nami home move` moves each one into `home/` and takes its line out:

```sh
nami home move --dry-run
nami home move
```

```yaml file="~/.config/nami/user.nami.yaml" diff
  packages:
-   - zed-editor:
-       ~/.config/zed/settings.json:
-         source: ./files/zed/settings.json
+   - zed-editor
```

## Say where a program's settings are

A package file says which files its program reads, with `settings-files:`. That's how nami knows whose file it is, keeps it when the program writes it, and links it while the program is installed.

```yaml file="packages/zed-editor/package.nami.yaml"
extends: zed-editor
settings-files:
  settings:
    path: ~/.config/zed/settings.json
    format: json
import:
  home-manager: programs.zed-editor
  options:
    userSettings: settings
    extensions: { to: settings, at: auto_install_extensions, each: true }
```

- `path:` is in a person's home (`~/...`) or the computer's `/etc` (`/etc/...`), or `linux:` and `mac:` with a path each. A `*` in the file's name makes one file per name, like Claude Code's rules.
- `format:` is `json`, `toml`, `yaml`, `ini`, `gitconfig`, `env` (`NAME=value` lines, as `go env -w` writes them) or `lines` (the text word for word).
- `import:` says which Home Manager option goes in which file, optionally under a key path (`at:`). `each: true` makes a list's items keys set to true, as Home Manager does with Zed's extensions. What import can't bring is listed at the end of the file it writes, with the reason given in `not-converted:`.

nami's own package files are in [examples/packages](https://github.com/shiolabs/nami/tree/main/examples/packages). To add a program, add its folder there with a pull request.

## Settings under a package

nami 0.25 took a program's settings as YAML under its package (`- zed-editor:` with `settings:` under it) and wrote the file from them. Files written that way keep working. To keep one as its own file, adopt it: `nami home adopt ~/.config/zed/settings.json` copies the file nami wrote into `home/` and takes `settings:` out from under the package.
